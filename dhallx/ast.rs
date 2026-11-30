//! Dhall AST: the expression enum (every variant carries its source location),
//! the parser.

use alloc::collections::VecDeque;
use alloc::rc::Rc;
use alloc::vec;
use alloc::vec::Vec;
use core::cell::RefCell;
use core::fmt::Display;

#[cfg(not(feature = "std"))]
use alloc::string::{String, ToString};

use crate::lex::{Lexer, Tok};
use crate::{Error, SLoc};

/// Builtin names the parser and the printer must agree on. `typecheck` keeps
/// its own copies of the first three; they should be imported from here.
pub(crate) const BUILTIN_NONE: &str = "None";
pub(crate) const BUILTIN_LIST: &str = "List";
pub(crate) const BUILTIN_OPTIONAL: &str = "Optional";

/// Field names of the `T::r` completion desugaring, fixed by the standard
const COMPLETION_DEFAULT: &str = "default";
const COMPLETION_TYPE: &str = "Type";

/// Field names of the `HH:MM:SS±HH:MM` desugaring, fixed by the standard
const TIME_FIELD: &str = "time";
const TIME_ZONE_FIELD: &str = "timeZone";

/// Binder name of the anonymous `A -> B` forall, fixed by the standard
const ANON_BINDER: &str = "_";

/// URL schemes that make an import remote rather than local
const HTTP_SCHEME: &str = "http://";
const HTTPS_SCHEME: &str = "https://";

/// The `using` keyword introducing an HTTP import's headers import
const USING_KEYWORD: &str = "using";

// Variables and binders

/// Binder definition, shared via `Rc` between the binding form and its `Var`
/// uses; the type checker caches the variable's type in `ty`.
#[derive(Debug)]
pub struct VarDef {
    pub name: Rc<str>,
    pub sloc: SLoc,
    /// Declared type: lambda/forall annotation, or a let's type annotation
    pub declared_type: Option<Rc<Expr>>,
    /// Bound value (let bindings); `None` for lambda/forall binders
    pub value: Option<Rc<Expr>>,
    /// Type checker cache: the type of the variable bound here
    pub ty: RefCell<Option<Rc<Expr>>>,
}

impl VarDef {
    /// Create a new binder definition
    pub fn new(name: Rc<str>, sloc: SLoc) -> Rc<Self> {
        Rc::new(Self {
            name,
            sloc,
            declared_type: None,
            value: None,
            ty: RefCell::new(None),
        })
    }

    /// A binder with a declared type: a lambda/forall annotation, or the
    /// anonymous binder of the `A -> B` arrow sugar
    pub fn with_type(name: Rc<str>, sloc: SLoc, ty: Option<Rc<Expr>>) -> Rc<Self> {
        Rc::new(Self {
            name,
            sloc,
            declared_type: ty,
            value: None,
            ty: RefCell::new(None),
        })
    }

    /// A `let` binder: optional type annotation plus the bound value
    pub fn with_value(
        name: Rc<str>,
        sloc: SLoc,
        declared_type: Option<Rc<Expr>>,
        value: Rc<Expr>,
    ) -> Rc<Self> {
        Rc::new(Self {
            name,
            sloc,
            declared_type,
            value: Some(value),
            ty: RefCell::new(None),
        })
    }
}

/// Equality ignores the type-checker cache and the source location: two
/// binders are equal when the binding header (name, declared type, value) is
/// equal. `Expr`'s `PartialEq` is location-free for the same reason, and the
/// `a == b` simplifications in `eval.rs` rely on it — comparing `sloc` here
/// made them silently miss every binder-carrying term.
impl PartialEq for VarDef {
    fn eq(&self, other: &Self) -> bool {
        self.name == other.name
            && self.declared_type == other.declared_type
            && self.value == other.value
    }
}

/// A variable use. `index` is name-based de Bruijn (`V(x, n)` counts
/// same-name binders; 0 after parsing); `def` points at the binder, or is
/// `None` when free.
#[derive(Clone, Debug)]
pub struct Var {
    pub name: Rc<str>,
    pub index: usize,
    pub def: Option<Rc<VarDef>>,
}

/// Equality compares name and index only (def differs across parses).
impl PartialEq for Var {
    fn eq(&self, other: &Self) -> bool {
        self.name == other.name && self.index == other.index
    }
}

impl Var {
    /// A free variable (not bound by any lambda/forall/let)
    pub fn free(name: Rc<str>) -> Self {
        Self {
            name,
            index: 0,
            def: None,
        }
    }
}

impl Display for Var {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(f, "{}", self.name)?;
        if self.index > 0 {
            write!(f, "@{}", self.index)?;
        }
        Ok(())
    }
}

/// An expression in the Dhall AST
/// Every child is an `Rc<Expr>`, so `Expr::clone` is a refcount bump and
/// tree passes can share the subtrees they do not change.
#[derive(Clone, Debug)]
pub enum Expr {
    Natural {
        value: u64,
        sloc: SLoc,
    },
    Integer {
        value: i64,
        sloc: SLoc,
    },
    Double {
        value: f64,
        sloc: SLoc,
    },
    Bool {
        value: bool,
        sloc: SLoc,
    },
    Text {
        value: Rc<str>,
        sloc: SLoc,
    },
    /// `HH:MM:SS[.frac]` time literal, raw text preserved (frac verbatim)
    TimeLit {
        value: Rc<str>,
        sloc: SLoc,
    },
    /// `YYYY-MM-DD` date literal, raw text
    DateLit {
        value: Rc<str>,
        sloc: SLoc,
    },
    /// `±HH:MM` time zone literal, raw text (sign included)
    TimeZoneLit {
        value: Rc<str>,
        sloc: SLoc,
    },
    /// `YYYY-MM-DDTHH:MM:SS[.frac][±HH:MM]` date-time literal, raw text
    DateTimeLit {
        value: Rc<str>,
        sloc: SLoc,
    },

    /// Variable use: bound (def points at its binder) or free
    Var {
        var: Var,
        sloc: SLoc,
    },
    /// Builtin constant: `Natural/fold`, `List/map`, etc.
    /// Resolved against the builtin registry during type checking.
    Builtin {
        name: Rc<str>,
        sloc: SLoc,
    },

    /// `Natural` as an expression
    NaturalType {
        sloc: SLoc,
    },
    IntegerType {
        sloc: SLoc,
    },
    DoubleType {
        sloc: SLoc,
    },
    BoolType {
        sloc: SLoc,
    },
    TextType {
        sloc: SLoc,
    },
    /// `Bytes`
    BytesType {
        sloc: SLoc,
    },
    /// `Time` as an expression
    TimeType {
        sloc: SLoc,
    },
    /// `Date` as an expression
    DateType {
        sloc: SLoc,
    },
    /// `TimeZone` as an expression
    TimeZoneType {
        sloc: SLoc,
    },
    /// `Type` as an expression
    TypeType {
        sloc: SLoc,
    },
    /// `Kind` as an expression
    KindType {
        sloc: SLoc,
    },
    /// `Sort` as an expression
    SortType {
        sloc: SLoc,
    },

    /// `λ(x : T) -> e`
    /// The annotation lives in `binder.declared_type`.
    Lambda {
        binder: Rc<VarDef>,
        body: Rc<Expr>,
        sloc: SLoc,
    },

    /// `f x`
    App {
        func: Rc<Expr>,
        arg: Rc<Expr>,
        sloc: SLoc,
    },

    /// `let x : T = v in e`
    /// The annotation lives in `binder.declared_type`, the bound value is
    /// shared between the node and `binder.value`.
    Let {
        binder: Rc<VarDef>,
        value: Rc<Expr>,
        body: Rc<Expr>,
        sloc: SLoc,
    },

    /// `if c then t else e`
    If {
        condition: Rc<Expr>,
        then_branch: Rc<Expr>,
        else_branch: Rc<Expr>,
        sloc: SLoc,
    },

    /// `e : t`
    Annot {
        expr: Rc<Expr>,
        type_annotation: Rc<Expr>,
        sloc: SLoc,
    },

    /// `assert : e : t`
    Assert {
        expr: Rc<Expr>,
        type_annotation: Rc<Expr>,
        sloc: SLoc,
    },

    /// `assert : e ≡ t`
    AssertEquiv {
        left: Rc<Expr>,
        right: Rc<Expr>,
        sloc: SLoc,
    },

    /// `forall(x : T) -> U` (also the desugared form of `T -> U`)
    /// The annotation lives in `binder.declared_type`.
    Forall {
        binder: Rc<VarDef>,
        body: Rc<Expr>,
        sloc: SLoc,
    },

    /// `x ∧ y` (combine records)
    Combine {
        left: Rc<Expr>,
        right: Rc<Expr>,
        sloc: SLoc,
    },

    /// `merge handlers union` or `merge handlers union : T`
    Merge {
        handlers: Rc<Expr>,
        union: Rc<Expr>,
        annot: Option<Rc<Expr>>,
        sloc: SLoc,
    },

    /// `toMap record` or `toMap record : T`
    ToMap {
        record: Rc<Expr>,
        annot: Option<Rc<Expr>>,
        sloc: SLoc,
    },

    /// `{ x = v, y = w }`
    Record {
        fields: Vec<(Rc<str>, Rc<Expr>)>,
        sloc: SLoc,
    },
    /// `{=}` - empty record literal
    EmptyRecord {
        sloc: SLoc,
    },
    /// `{ x : T, y : U }` - record type
    RecordType {
        fields: Vec<(Rc<str>, Rc<Expr>)>,
        sloc: SLoc,
    },

    /// `e.x`
    FieldAccess {
        record: Rc<Expr>,
        field: Rc<str>,
        sloc: SLoc,
    },

    /// `e.{ x, y, ... }` — multi-field projection
    ProjectByLabels {
        record: Rc<Expr>,
        fields: Vec<Rc<str>>,
        sloc: SLoc,
    },

    /// `e.(s)` — projection by (record) type
    ProjectByType {
        record: Rc<Expr>,
        selector: Rc<Expr>,
        sloc: SLoc,
    },

    /// `e with k.ks… = v` (path components; `?` descends into an `Optional`)
    FieldModification {
        record: Rc<Expr>,
        path: Vec<PathComponent>,
        value: Rc<Expr>,
        sloc: SLoc,
    },

    /// `[1, 2, 3]`
    ListLiteral {
        elems: Vec<Rc<Expr>>,
        sloc: SLoc,
    },
    /// `[] : List T`. `annot` is the *whole* `List T` type, not the element
    /// type: the parser stores the annotation as written and the normalizer
    /// stores the `ListType` wrapper, and `Display`/`typecheck` both expect
    /// that. (`ListType::elem_type` is the element type.)
    EmptyList {
        annot: Rc<Expr>,
        sloc: SLoc,
    },
    /// `List T` as a type
    ListType {
        elem_type: Rc<Expr>,
        sloc: SLoc,
    },
    /// `xs # x` (list append)
    ListAppend {
        list: Rc<Expr>,
        element: Rc<Expr>,
        sloc: SLoc,
    },

    /// `Some x`
    OptionalSome {
        value: Rc<Expr>,
        sloc: SLoc,
    },
    /// `None T` or `[] : Optional T`
    OptionalNone {
        elem_type: Rc<Expr>,
        sloc: SLoc,
    },
    /// `Optional T`
    OptionalType {
        elem_type: Rc<Expr>,
        sloc: SLoc,
    },

    /// `<Left : T | Right : U>.Left x` — carries the full union type so the
    /// literal is typed as the whole union, not a singleton. `value: None`
    /// for a bare alternative (`<Left | Right>.Left`).
    UnionLiteral {
        constructor: Rc<str>,
        value: Option<Rc<Expr>>,
        union_type: Rc<Expr>,
        sloc: SLoc,
    },
    /// `<Left : T | Right : U>` — `None` payload is a bare alternative
    /// (`<Left | Right>`)
    UnionType {
        alts: Vec<(Rc<str>, Option<Rc<Expr>>)>,
        sloc: SLoc,
    },

    /// `T ⩓ U` (combine types)
    CombineTypes {
        left: Rc<Expr>,
        right: Rc<Expr>,
        sloc: SLoc,
    },
    /// `T ≡ U` (type equivalence)
    TypeEquiv {
        left: Rc<Expr>,
        right: Rc<Expr>,
        sloc: SLoc,
    },
    /// `x // y` (prefer)
    Prefer {
        left: Rc<Expr>,
        right: Rc<Expr>,
        sloc: SLoc,
    },

    /// `List T` (desugared form)
    TypeApp {
        tycon: Rc<Expr>,
        arg: Rc<Expr>,
        sloc: SLoc,
    },

    /// An import: `./path`, `env:VAR`, `https://…`, `missing`, with optional
    /// `sha256:…` hash and `as Text|Bytes|Location` mode. Stays in the AST
    /// until [`Context::resolve_imports`] replaces it with the fetched
    /// expression (the lib itself never performs I/O).
    Import {
        import: ImportExpr,
        sloc: SLoc,
    },
    /// `left ? right` — import alternative: resolve `left`, fall back to
    /// `right` on any resolution error. Handled by `resolve_imports`.
    ImportAlt {
        left: Rc<Expr>,
        right: Rc<Expr>,
        sloc: SLoc,
    },

    And {
        left: Rc<Expr>,
        right: Rc<Expr>,
        sloc: SLoc,
    },
    Or {
        left: Rc<Expr>,
        right: Rc<Expr>,
        sloc: SLoc,
    },
    Not {
        operand: Rc<Expr>,
        sloc: SLoc,
    },

    Equal {
        left: Rc<Expr>,
        right: Rc<Expr>,
        sloc: SLoc,
    },
    NotEqual {
        left: Rc<Expr>,
        right: Rc<Expr>,
        sloc: SLoc,
    },
    Less {
        left: Rc<Expr>,
        right: Rc<Expr>,
        sloc: SLoc,
    },
    LessOrEqual {
        left: Rc<Expr>,
        right: Rc<Expr>,
        sloc: SLoc,
    },
    Greater {
        left: Rc<Expr>,
        right: Rc<Expr>,
        sloc: SLoc,
    },
    GreaterOrEqual {
        left: Rc<Expr>,
        right: Rc<Expr>,
        sloc: SLoc,
    },

    Add {
        left: Rc<Expr>,
        right: Rc<Expr>,
        sloc: SLoc,
    },
    Subtract {
        left: Rc<Expr>,
        right: Rc<Expr>,
        sloc: SLoc,
    },
    Multiply {
        left: Rc<Expr>,
        right: Rc<Expr>,
        sloc: SLoc,
    },
    Divide {
        left: Rc<Expr>,
        right: Rc<Expr>,
        sloc: SLoc,
    },
    Modulo {
        left: Rc<Expr>,
        right: Rc<Expr>,
        sloc: SLoc,
    },

    TextConcat {
        left: Rc<Expr>,
        right: Rc<Expr>,
        sloc: SLoc,
    },

    /// A string with interpolation: `"Hello ${name}"`
    /// Stored as a list of alternating text and expression parts
    InterpolatedText {
        parts: Vec<InterpolationPart>,
        sloc: SLoc,
    },
    /// `0x"..."` bytes literal; raw hex content, case preserved
    Bytes {
        value: Rc<str>,
        sloc: SLoc,
    },
    /// A `Map k v` value (core extension type): a persistent ref-counted tree.
    /// Never produced by the parser, only by the `Map/*` builtins during
    /// normalization.
    Map {
        map: Rc<crate::map::PMap>,
        sloc: SLoc,
    },
}

impl PartialEq for Expr {
    /// Structural equality, ignoring `sloc`: a source location is not part of
    /// a term's identity. Doubles compare by binary encoding, per the
    /// standard's equivalence rule (`NaN ≡ NaN`, `+0.0 ≢ -0.0`).
    fn eq(&self, other: &Self) -> bool {
        // Different variants are never equal, so the match below only has to
        // cover same-variant pairs and can reject a forgotten arm loudly.
        if core::mem::discriminant(self) != core::mem::discriminant(other) {
            return false;
        }
        match (self, other) {
            (Expr::Natural { value: a, .. }, Expr::Natural { value: b, .. }) => a == b,
            (Expr::Integer { value: a, .. }, Expr::Integer { value: b, .. }) => a == b,
            (Expr::Double { value: a, .. }, Expr::Double { value: b, .. }) => {
                a.to_bits() == b.to_bits() || (a.is_nan() && b.is_nan())
            }
            (Expr::Bool { value: a, .. }, Expr::Bool { value: b, .. }) => a == b,
            (Expr::Text { value: a, .. }, Expr::Text { value: b, .. }) => a == b,
            (Expr::TimeLit { value: a, .. }, Expr::TimeLit { value: b, .. }) => a == b,
            (Expr::DateLit { value: a, .. }, Expr::DateLit { value: b, .. }) => a == b,
            (Expr::TimeZoneLit { value: a, .. }, Expr::TimeZoneLit { value: b, .. }) => a == b,
            (Expr::DateTimeLit { value: a, .. }, Expr::DateTimeLit { value: b, .. }) => a == b,
            (Expr::Var { var: a, .. }, Expr::Var { var: b, .. }) => a == b,
            (Expr::Builtin { name: a, .. }, Expr::Builtin { name: b, .. }) => a == b,
            (Expr::NaturalType { .. }, Expr::NaturalType { .. }) => true,
            (Expr::IntegerType { .. }, Expr::IntegerType { .. }) => true,
            (Expr::DoubleType { .. }, Expr::DoubleType { .. }) => true,
            (Expr::BoolType { .. }, Expr::BoolType { .. }) => true,
            (Expr::TextType { .. }, Expr::TextType { .. }) => true,
            (Expr::BytesType { .. }, Expr::BytesType { .. }) => true,
            (Expr::TimeType { .. }, Expr::TimeType { .. }) => true,
            (Expr::DateType { .. }, Expr::DateType { .. }) => true,
            (Expr::TimeZoneType { .. }, Expr::TimeZoneType { .. }) => true,
            (Expr::TypeType { .. }, Expr::TypeType { .. }) => true,
            (Expr::KindType { .. }, Expr::KindType { .. }) => true,
            (Expr::SortType { .. }, Expr::SortType { .. }) => true,
            (
                Expr::Lambda {
                    binder: a0,
                    body: a1,
                    ..
                },
                Expr::Lambda {
                    binder: b0,
                    body: b1,
                    ..
                },
            ) => a0 == b0 && a1 == b1,
            (
                Expr::App {
                    func: a0, arg: a1, ..
                },
                Expr::App {
                    func: b0, arg: b1, ..
                },
            ) => a0 == b0 && a1 == b1,
            (
                Expr::Let {
                    binder: a0,
                    value: a1,
                    body: a2,
                    ..
                },
                Expr::Let {
                    binder: b0,
                    value: b1,
                    body: b2,
                    ..
                },
            ) => a0 == b0 && a1 == b1 && a2 == b2,
            (
                Expr::If {
                    condition: a0,
                    then_branch: a1,
                    else_branch: a2,
                    ..
                },
                Expr::If {
                    condition: b0,
                    then_branch: b1,
                    else_branch: b2,
                    ..
                },
            ) => a0 == b0 && a1 == b1 && a2 == b2,
            (
                Expr::Annot {
                    expr: a0,
                    type_annotation: a1,
                    ..
                },
                Expr::Annot {
                    expr: b0,
                    type_annotation: b1,
                    ..
                },
            ) => a0 == b0 && a1 == b1,
            (
                Expr::Assert {
                    expr: a0,
                    type_annotation: a1,
                    ..
                },
                Expr::Assert {
                    expr: b0,
                    type_annotation: b1,
                    ..
                },
            ) => a0 == b0 && a1 == b1,
            (
                Expr::AssertEquiv {
                    left: a0,
                    right: a1,
                    ..
                },
                Expr::AssertEquiv {
                    left: b0,
                    right: b1,
                    ..
                },
            ) => a0 == b0 && a1 == b1,
            (
                Expr::Forall {
                    binder: a0,
                    body: a1,
                    ..
                },
                Expr::Forall {
                    binder: b0,
                    body: b1,
                    ..
                },
            ) => a0 == b0 && a1 == b1,
            (
                Expr::Combine {
                    left: a0,
                    right: a1,
                    ..
                },
                Expr::Combine {
                    left: b0,
                    right: b1,
                    ..
                },
            ) => a0 == b0 && a1 == b1,
            (
                Expr::Merge {
                    handlers: a0,
                    union: a1,
                    annot: a2,
                    ..
                },
                Expr::Merge {
                    handlers: b0,
                    union: b1,
                    annot: b2,
                    ..
                },
            ) => a0 == b0 && a1 == b1 && a2 == b2,
            (
                Expr::ToMap {
                    record: a0,
                    annot: a1,
                    ..
                },
                Expr::ToMap {
                    record: b0,
                    annot: b1,
                    ..
                },
            ) => a0 == b0 && a1 == b1,
            (Expr::Record { fields: a, .. }, Expr::Record { fields: b, .. }) => a == b,
            (Expr::EmptyRecord { .. }, Expr::EmptyRecord { .. }) => true,
            (Expr::RecordType { fields: a, .. }, Expr::RecordType { fields: b, .. }) => a == b,
            (
                Expr::FieldAccess {
                    record: a0,
                    field: a1,
                    ..
                },
                Expr::FieldAccess {
                    record: b0,
                    field: b1,
                    ..
                },
            ) => a0 == b0 && a1 == b1,
            (
                Expr::ProjectByLabels {
                    record: a0,
                    fields: a1,
                    ..
                },
                Expr::ProjectByLabels {
                    record: b0,
                    fields: b1,
                    ..
                },
            ) => a0 == b0 && a1 == b1,
            (
                Expr::ProjectByType {
                    record: a0,
                    selector: a1,
                    ..
                },
                Expr::ProjectByType {
                    record: b0,
                    selector: b1,
                    ..
                },
            ) => a0 == b0 && a1 == b1,
            (
                Expr::FieldModification {
                    record: a0,
                    path: a1,
                    value: a2,
                    ..
                },
                Expr::FieldModification {
                    record: b0,
                    path: b1,
                    value: b2,
                    ..
                },
            ) => a0 == b0 && a1 == b1 && a2 == b2,
            (Expr::ListLiteral { elems: a, .. }, Expr::ListLiteral { elems: b, .. }) => a == b,
            (Expr::EmptyList { annot: a, .. }, Expr::EmptyList { annot: b, .. }) => a == b,
            (Expr::ListType { elem_type: a, .. }, Expr::ListType { elem_type: b, .. }) => a == b,
            (
                Expr::ListAppend {
                    list: a0,
                    element: a1,
                    ..
                },
                Expr::ListAppend {
                    list: b0,
                    element: b1,
                    ..
                },
            ) => a0 == b0 && a1 == b1,
            (Expr::OptionalSome { value: a, .. }, Expr::OptionalSome { value: b, .. }) => a == b,
            (Expr::OptionalNone { elem_type: a, .. }, Expr::OptionalNone { elem_type: b, .. }) => {
                a == b
            }
            (Expr::OptionalType { elem_type: a, .. }, Expr::OptionalType { elem_type: b, .. }) => {
                a == b
            }
            (
                Expr::UnionLiteral {
                    constructor: a0,
                    value: a1,
                    union_type: a2,
                    ..
                },
                Expr::UnionLiteral {
                    constructor: b0,
                    value: b1,
                    union_type: b2,
                    ..
                },
            ) => a0 == b0 && a1 == b1 && a2 == b2,
            (Expr::UnionType { alts: a, .. }, Expr::UnionType { alts: b, .. }) => a == b,
            (
                Expr::CombineTypes {
                    left: a0,
                    right: a1,
                    ..
                },
                Expr::CombineTypes {
                    left: b0,
                    right: b1,
                    ..
                },
            ) => a0 == b0 && a1 == b1,
            (
                Expr::TypeEquiv {
                    left: a0,
                    right: a1,
                    ..
                },
                Expr::TypeEquiv {
                    left: b0,
                    right: b1,
                    ..
                },
            ) => a0 == b0 && a1 == b1,
            (
                Expr::Prefer {
                    left: a0,
                    right: a1,
                    ..
                },
                Expr::Prefer {
                    left: b0,
                    right: b1,
                    ..
                },
            ) => a0 == b0 && a1 == b1,
            (
                Expr::TypeApp {
                    tycon: a0, arg: a1, ..
                },
                Expr::TypeApp {
                    tycon: b0, arg: b1, ..
                },
            ) => a0 == b0 && a1 == b1,
            (Expr::Import { import: a, .. }, Expr::Import { import: b, .. }) => a == b,
            (
                Expr::ImportAlt {
                    left: a0,
                    right: a1,
                    ..
                },
                Expr::ImportAlt {
                    left: b0,
                    right: b1,
                    ..
                },
            ) => a0 == b0 && a1 == b1,
            (
                Expr::And {
                    left: a0,
                    right: a1,
                    ..
                },
                Expr::And {
                    left: b0,
                    right: b1,
                    ..
                },
            ) => a0 == b0 && a1 == b1,
            (
                Expr::Or {
                    left: a0,
                    right: a1,
                    ..
                },
                Expr::Or {
                    left: b0,
                    right: b1,
                    ..
                },
            ) => a0 == b0 && a1 == b1,
            (Expr::Not { operand: a, .. }, Expr::Not { operand: b, .. }) => a == b,
            (
                Expr::Equal {
                    left: a0,
                    right: a1,
                    ..
                },
                Expr::Equal {
                    left: b0,
                    right: b1,
                    ..
                },
            ) => a0 == b0 && a1 == b1,
            (
                Expr::NotEqual {
                    left: a0,
                    right: a1,
                    ..
                },
                Expr::NotEqual {
                    left: b0,
                    right: b1,
                    ..
                },
            ) => a0 == b0 && a1 == b1,
            (
                Expr::Less {
                    left: a0,
                    right: a1,
                    ..
                },
                Expr::Less {
                    left: b0,
                    right: b1,
                    ..
                },
            ) => a0 == b0 && a1 == b1,
            (
                Expr::LessOrEqual {
                    left: a0,
                    right: a1,
                    ..
                },
                Expr::LessOrEqual {
                    left: b0,
                    right: b1,
                    ..
                },
            ) => a0 == b0 && a1 == b1,
            (
                Expr::Greater {
                    left: a0,
                    right: a1,
                    ..
                },
                Expr::Greater {
                    left: b0,
                    right: b1,
                    ..
                },
            ) => a0 == b0 && a1 == b1,
            (
                Expr::GreaterOrEqual {
                    left: a0,
                    right: a1,
                    ..
                },
                Expr::GreaterOrEqual {
                    left: b0,
                    right: b1,
                    ..
                },
            ) => a0 == b0 && a1 == b1,
            (
                Expr::Add {
                    left: a0,
                    right: a1,
                    ..
                },
                Expr::Add {
                    left: b0,
                    right: b1,
                    ..
                },
            ) => a0 == b0 && a1 == b1,
            (
                Expr::Subtract {
                    left: a0,
                    right: a1,
                    ..
                },
                Expr::Subtract {
                    left: b0,
                    right: b1,
                    ..
                },
            ) => a0 == b0 && a1 == b1,
            (
                Expr::Multiply {
                    left: a0,
                    right: a1,
                    ..
                },
                Expr::Multiply {
                    left: b0,
                    right: b1,
                    ..
                },
            ) => a0 == b0 && a1 == b1,
            (
                Expr::Divide {
                    left: a0,
                    right: a1,
                    ..
                },
                Expr::Divide {
                    left: b0,
                    right: b1,
                    ..
                },
            ) => a0 == b0 && a1 == b1,
            (
                Expr::Modulo {
                    left: a0,
                    right: a1,
                    ..
                },
                Expr::Modulo {
                    left: b0,
                    right: b1,
                    ..
                },
            ) => a0 == b0 && a1 == b1,
            (
                Expr::TextConcat {
                    left: a0,
                    right: a1,
                    ..
                },
                Expr::TextConcat {
                    left: b0,
                    right: b1,
                    ..
                },
            ) => a0 == b0 && a1 == b1,
            (Expr::InterpolatedText { parts: a, .. }, Expr::InterpolatedText { parts: b, .. }) => {
                a == b
            }
            (Expr::Bytes { value: a, .. }, Expr::Bytes { value: b, .. }) => a == b,
            (Expr::Map { map: a, .. }, Expr::Map { map: b, .. }) => a == b,
            _ => unreachable!("missing PartialEq arm"),
        }
    }
}

/// What an import points at
#[derive(Clone, Debug, PartialEq)]
pub enum ImportKind {
    /// `./x.dhall`, `../x.dhall`, `/x.dhall`, `~/x.dhall` (path as written,
    /// quoted segments already unquoted)
    Local(Rc<str>),
    /// `env:VAR`
    Env(Rc<str>),
    /// `http://…` / `https://…`
    Remote(Rc<str>),
    /// `missing`
    Missing,
}

impl Display for ImportKind {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            ImportKind::Local(p) | ImportKind::Remote(p) => write!(f, "{}", p),
            ImportKind::Env(v) => write!(f, "env:{}", v),
            ImportKind::Missing => write!(f, "missing"),
        }
    }
}

/// The `as Text` / `as Bytes` / `as Location` import mode
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ImportMode {
    Text,
    Bytes,
    Location,
}

impl Display for ImportMode {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str(match self {
            ImportMode::Text => "Text",
            ImportMode::Bytes => "Bytes",
            ImportMode::Location => "Location",
        })
    }
}

/// An unresolved import expression (see `Expr::Import`)
#[derive(Clone, Debug, PartialEq)]
pub struct ImportExpr {
    pub kind: ImportKind,
    /// `sha256:…` semantic hash (hex digits only)
    pub hash: Option<Rc<str>>,
    pub mode: Option<ImportMode>,
    /// `using <import>`: the import supplying HTTP headers. Parsed and
    /// round-tripped, but never fetched — dhallx resolves local and `env:`
    /// imports only.
    pub headers: Option<Rc<Expr>>,
}

/// One component of a `with` path: a record label or `?` (descend `Optional`)
#[derive(Clone, Debug, PartialEq)]
pub enum PathComponent {
    Label(Rc<str>),
    DescendOptional,
}

impl Display for PathComponent {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            PathComponent::Label(l) => write!(f, "{}", l),
            PathComponent::DescendOptional => write!(f, "?"),
        }
    }
}

/// A part of an interpolated string
#[derive(Clone, Debug, PartialEq)]
pub enum InterpolationPart {
    /// Plain text
    Text(Rc<str>),
    /// Embedded expression: `${expr}`
    Expr(Rc<Expr>), // Rc for potential sharing
}

/// Strip the common indentation of a `''...''` literal per the standard:
/// drop whitespace-only first/last lines, remove the minimal indent.
fn strip_multiline_indent(parts: Vec<InterpolationPart>) -> Vec<InterpolationPart> {
    use InterpolationPart::{Expr, Text};

    // Split into lines; each line holds text chunks and expr markers.
    let mut lines: Vec<Vec<InterpolationPart>> = vec![Vec::new()];
    for part in parts {
        match part {
            Text(t) => {
                let mut rest = &t[..];
                loop {
                    match rest.find('\n') {
                        Some(i) => {
                            let (head, tail) = rest.split_at(i);
                            if !head.is_empty() {
                                lines.last_mut().unwrap().push(Text(Rc::from(head)));
                            }
                            lines.push(Vec::new());
                            rest = &tail[1..];
                        }
                        None => {
                            if !rest.is_empty() {
                                lines.last_mut().unwrap().push(Text(Rc::from(rest)));
                            }
                            break;
                        }
                    }
                }
            }
            Expr(e) => lines.last_mut().unwrap().push(Expr(e)),
        }
    }

    let has_content = |l: &Vec<InterpolationPart>| {
        l.iter().any(|p| match p {
            Expr(_) => true,
            Text(t) => t.chars().any(|c| c != ' ' && c != '\t'),
        })
    };
    // a whitespace-only first line (right after the opening `''`) is dropped
    if lines.len() > 1 && !has_content(&lines[0]) {
        lines.remove(0);
    }

    // minimal indentation over ALL remaining lines (the whitespace-only
    // line before the closing `''` counts towards the minimum)
    let indent_of = |l: &Vec<InterpolationPart>| -> usize {
        let mut n = 0;
        for p in l {
            match p {
                Expr(_) => return n,
                Text(t) => {
                    for c in t.chars() {
                        if c == ' ' || c == '\t' {
                            n += 1;
                        } else {
                            return n;
                        }
                    }
                }
            }
        }
        n
    };
    // zero-length lines don't constrain the indentation (whitespace-only
    // lines do — their whitespace counts)
    let min_indent = lines
        .iter()
        .filter(|l| {
            l.iter().any(|p| match p {
                Expr(_) => true,
                Text(t) => !t.is_empty(),
            })
        })
        .map(indent_of)
        .min()
        .unwrap_or(0);

    // remove min_indent leading whitespace chars from every line
    for l in lines.iter_mut() {
        let mut remaining = min_indent;
        for p in l.iter_mut() {
            if remaining == 0 {
                break;
            }
            if let Text(t) = p {
                let mut stripped = String::new();
                let mut chars = t.chars();
                for c in chars.by_ref() {
                    if remaining > 0 && (c == ' ' || c == '\t') {
                        remaining -= 1;
                    } else {
                        stripped.push(c);
                        break;
                    }
                }
                stripped.extend(chars);
                *t = Rc::from(stripped.as_str());
            }
        }
    }

    // a whitespace-only last line (before the closing `''`) is removed but
    // keeps the newline separating it from the previous line
    if lines.len() > 1 && !has_content(lines.last().unwrap()) {
        lines.last_mut().unwrap().clear();
    }

    // reassemble, joining lines with '\n'
    let mut out: Vec<InterpolationPart> = Vec::new();
    for (i, l) in lines.iter().enumerate() {
        if i > 0 {
            match out.last_mut() {
                Some(Text(t)) => {
                    let mut s = t.to_string();
                    s.push('\n');
                    *t = Rc::from(s.as_str());
                }
                _ => out.push(Text(Rc::from("\n"))),
            }
        }
        out.extend(l.iter().cloned());
    }
    out.retain(|p| match p {
        Text(t) => !t.is_empty(),
        _ => true,
    });
    out
}

impl Display for InterpolationPart {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            InterpolationPart::Text(s) => {
                if ESCAPE_TEXT.load(core::sync::atomic::Ordering::Relaxed) {
                    write!(f, "{}", escape_text(s))
                } else {
                    write!(f, "{}", s)
                }
            }
            InterpolationPart::Expr(node) => write!(f, "${{{}}}", node),
        }
    }
}

/// Printing precedence, mirroring the parser's operator chain: a child is
/// parenthesized when its own level is looser than the context's.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Prec {
    /// literals, variables, records, lists, `(e)`
    Atom,
    /// `.x`, `.{ x }`, `.(T)`
    Select,
    /// `T::r`
    Completion,
    /// `f x`, `Some x`, `None T`, `merge h u`, `toMap r`, `List T`
    App,
    /// `!=`
    NotEqual,
    /// `==`
    Equal,
    /// `*`, `/`, `%`
    Times,
    /// `⩓`
    CombineTypes,
    /// `⫽`
    Prefer,
    /// `∧`
    Combine,
    /// `&&`
    And,
    /// `#`
    ListAppend,
    /// `++`
    TextAppend,
    /// `+`, `-`
    Plus,
    /// `<`, `<=`, `>`, `>=` (dhallx extension)
    Compare,
    /// `||`
    Or,
    /// `?`
    ImportAlt,
    /// `≡`
    Equiv,
    /// `let`, `if`, `forall`, `assert`, `with`, `[] : T`, `merge h u : T`
    Lowest,
}

impl Prec {
    /// The next tighter level: the right operand of a left-associative
    /// operator must bind at least this tightly to print without parens.
    pub fn tighter(self) -> Self {
        match self {
            Prec::Atom => Prec::Atom,
            Prec::Select => Prec::Atom,
            Prec::Completion => Prec::Select,
            Prec::App => Prec::Completion,
            Prec::NotEqual => Prec::App,
            Prec::Equal => Prec::NotEqual,
            Prec::Times => Prec::Equal,
            Prec::CombineTypes => Prec::Times,
            Prec::Prefer => Prec::CombineTypes,
            Prec::Combine => Prec::Prefer,
            Prec::And => Prec::Combine,
            Prec::ListAppend => Prec::And,
            Prec::TextAppend => Prec::ListAppend,
            Prec::Plus => Prec::TextAppend,
            Prec::Compare => Prec::Plus,
            Prec::Or => Prec::Compare,
            Prec::ImportAlt => Prec::Or,
            Prec::Equiv => Prec::ImportAlt,
            Prec::Lowest => Prec::Equiv,
        }
    }
}

/// Escape a text chunk for printing inside a double-quoted string, so the
/// output re-parses to the same value (`"`, `\`, `$`, and control chars).
/// When set, `Display`/`to_prec_string` escape text literals so the output
/// re-parses (`"`, `\`, `$`, control chars). `Display` proper keeps the raw
/// form (the dhall-lang conformance expectations encode it); only the
/// `--format` pretty-printer's one-line renderer sets the flag.
static ESCAPE_TEXT: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);

/// Escape a text chunk for printing inside a double-quoted string.
pub(crate) fn escape_text(s: &str) -> alloc::string::String {
    let mut out = alloc::string::String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '$' => out.push_str("\\$"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 || c as u32 == 0x7f => {
                out.push_str(&alloc::format!("\\u{{{:x}}}", c as u32))
            }
            c => out.push(c),
        }
    }
    out
}

/// Print the record side of a projection. Imports need explicit parens:
/// `(./x.dhall).f` — bare `./x.dhall.f` would lex as one longer import path.
fn fmt_projection_record(record: &Expr, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
    if matches!(record, Expr::Import { .. } | Expr::ImportAlt { .. }) {
        write!(f, "(")?;
        record.fmt_prec(Prec::Lowest, f)?;
        write!(f, ")")
    } else {
        record.fmt_prec(Prec::Select, f)
    }
}

/// Print `left OP right` at `prec`: the left operand may share the level
/// (left-associative), the right one must bind tighter.
fn fmt_binary(
    left: &Expr,
    op: &str,
    right: &Expr,
    prec: Prec,
    f: &mut core::fmt::Formatter<'_>,
) -> core::fmt::Result {
    left.fmt_prec(prec, f)?;
    write!(f, " {} ", op)?;
    right.fmt_prec(prec.tighter(), f)
}

/// Print `head arg` for the keyword and type-constructor forms: the argument is
/// an import-expression, so it must bind at `Completion`.
fn fmt_head_arg(head: &str, arg: &Expr, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
    write!(f, "{} ", head)?;
    arg.fmt_prec(Prec::Completion, f)
}

impl Display for Expr {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        self.fmt_prec(Prec::Lowest, f)
    }
}

/// `self` rendered on one line, parenthesized when its own precedence is
/// looser than `parent` — the `--format` pretty-printer's one-line fallback.
pub fn to_prec_string(e: &Expr, parent: Prec) -> alloc::string::String {
    struct PrecDisplay<'a>(&'a Expr, Prec);
    impl core::fmt::Display for PrecDisplay<'_> {
        fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
            self.0.fmt_prec(self.1, f)
        }
    }
    use alloc::string::ToString;
    use core::sync::atomic::Ordering;
    ESCAPE_TEXT.store(true, Ordering::Relaxed);
    let s = PrecDisplay(e, parent).to_string();
    ESCAPE_TEXT.store(false, Ordering::Relaxed);
    s
}

impl Expr {
    /// The printing precedence of this node's top-level form.
    fn prec(&self) -> Prec {
        match self {
            Expr::Natural { .. }
            | Expr::Integer { .. }
            | Expr::Double { .. }
            | Expr::Bool { .. }
            | Expr::Text { .. }
            | Expr::Bytes { .. }
            | Expr::Map { .. }
            | Expr::TimeLit { .. }
            | Expr::DateLit { .. }
            | Expr::TimeZoneLit { .. }
            | Expr::DateTimeLit { .. }
            | Expr::Var { .. }
            | Expr::Builtin { .. }
            | Expr::NaturalType { .. }
            | Expr::IntegerType { .. }
            | Expr::DoubleType { .. }
            | Expr::BoolType { .. }
            | Expr::TextType { .. }
            | Expr::BytesType { .. }
            | Expr::TimeType { .. }
            | Expr::DateType { .. }
            | Expr::TimeZoneType { .. }
            | Expr::TypeType { .. }
            | Expr::KindType { .. }
            | Expr::SortType { .. }
            | Expr::Record { .. }
            | Expr::EmptyRecord { .. }
            | Expr::RecordType { .. }
            | Expr::ListLiteral { .. }
            | Expr::UnionType { .. }
            | Expr::InterpolatedText { .. }
            | Expr::Import { .. }
            // `Annot` prints its own parentheses, so it is an atom
            | Expr::Annot { .. } => Prec::Atom,
            Expr::FieldAccess { .. }
            | Expr::ProjectByLabels { .. }
            | Expr::ProjectByType { .. }
            | Expr::UnionLiteral { value: None, .. } => Prec::Select,
            Expr::App { .. }
            | Expr::OptionalSome { .. }
            | Expr::OptionalNone { .. }
            | Expr::ListType { .. }
            | Expr::OptionalType { .. }
            | Expr::TypeApp { .. }
            | Expr::UnionLiteral { value: Some(_), .. } => Prec::App,
            // `!` binds tighter than every binary operator
            Expr::Not { .. } | Expr::NotEqual { .. } => Prec::NotEqual,
            Expr::Equal { .. } => Prec::Equal,
            Expr::Multiply { .. } | Expr::Divide { .. } | Expr::Modulo { .. } => Prec::Times,
            Expr::CombineTypes { .. } => Prec::CombineTypes,
            Expr::Prefer { .. } => Prec::Prefer,
            Expr::Combine { .. } => Prec::Combine,
            Expr::And { .. } => Prec::And,
            Expr::ListAppend { .. } => Prec::ListAppend,
            Expr::TextConcat { .. } => Prec::TextAppend,
            Expr::Add { .. } | Expr::Subtract { .. } => Prec::Plus,
            Expr::Less { .. }
            | Expr::LessOrEqual { .. }
            | Expr::Greater { .. }
            | Expr::GreaterOrEqual { .. } => Prec::Compare,
            Expr::Or { .. } => Prec::Or,
            Expr::ImportAlt { .. } => Prec::ImportAlt,
            Expr::TypeEquiv { .. } => Prec::Equiv,
            Expr::Lambda { .. }
            | Expr::Let { .. }
            | Expr::If { .. }
            | Expr::Forall { .. }
            | Expr::Assert { .. }
            | Expr::AssertEquiv { .. }
            | Expr::FieldModification { .. }
            | Expr::EmptyList { .. }
            | Expr::Merge { annot: Some(_), .. }
            | Expr::ToMap { annot: Some(_), .. } => Prec::Lowest,
            Expr::Merge { annot: None, .. } | Expr::ToMap { annot: None, .. } => Prec::App,
        }
    }

    /// Whether this node must be parenthesized when printed at `parent`
    /// (its own precedence is looser than the context's).
    pub fn needs_parens(&self, parent: Prec) -> bool {
        self.prec() > parent
    }

    /// Render this expression, parenthesizing it when its own precedence is
    /// looser than `parent`'s.
    fn fmt_prec(&self, parent: Prec, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        if self.prec() > parent {
            write!(f, "(")?;
            self.fmt_inner(f)?;
            write!(f, ")")
        } else {
            self.fmt_inner(f)
        }
    }

    fn fmt_inner(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            // Literals
            Expr::Natural { value: n, .. } => write!(f, "{}", n),
            Expr::Integer { value: n, .. } => write!(f, "{}", n),
            Expr::Double { value: n, .. } => {
                // Infinities print as the re-parseable Dhall literals
                // `+Infinity`/`-Infinity` (Rust's `inf`/`-inf` are not);
                // NaN prints as `NaN` via the `{}` arm below.
                if n.is_infinite() {
                    return write!(f, "{}", if *n > 0.0 { "+Infinity" } else { "-Infinity" });
                }
                // `fract` is std-only; `n % 1.0 == 0.0` is the core equivalent
                if n % 1.0 == 0.0 {
                    write!(f, "{}.0", n)
                } else {
                    write!(f, "{}", n)
                }
            }
            Expr::Bool { value: b, .. } => write!(f, "{}", if *b { "True" } else { "False" }),
            Expr::Bytes { value: h, .. } => write!(f, "0x\"{}\"", h),
            Expr::Map { map: m, .. } => {
                write!(f, "<map ")?;
                for (i, (k, v)) in m.iter().iter().enumerate() {
                    if i > 0 {
                        write!(f, ", ")?;
                    }
                    match k {
                        crate::map::MapKey::Text(t) => write!(f, "\"{}\"", t)?,
                        crate::map::MapKey::Natural(n) => write!(f, "{}", n)?,
                    }
                    write!(f, " = ")?;
                    v.fmt_prec(Prec::Lowest, f)?;
                }
                write!(f, ">")
            }
            Expr::Text { value: s, .. } => {
                if ESCAPE_TEXT.load(core::sync::atomic::Ordering::Relaxed) {
                    write!(f, "\"{}\"", escape_text(s))
                } else {
                    write!(f, "\"{}\"", s)
                }
            }
            Expr::TimeLit { value: t, .. } => write!(f, "{}", t),
            Expr::DateLit { value: d, .. } => write!(f, "{}", d),
            Expr::TimeZoneLit { value: z, .. } => write!(f, "{}", z),
            Expr::DateTimeLit { value: dt, .. } => write!(f, "{}", dt),

            // Variables
            Expr::Var { var, .. } => write!(f, "{}", var),
            Expr::Builtin { name, .. } => write!(f, "{}", name),

            // Primitive types
            Expr::NaturalType { .. } => write!(f, "Natural"),
            Expr::IntegerType { .. } => write!(f, "Integer"),
            Expr::DoubleType { .. } => write!(f, "Double"),
            Expr::BoolType { .. } => write!(f, "Bool"),
            Expr::BytesType { .. } => write!(f, "Bytes"),
            Expr::TextType { .. } => write!(f, "Text"),
            Expr::TimeType { .. } => write!(f, "Time"),
            Expr::DateType { .. } => write!(f, "Date"),
            Expr::TimeZoneType { .. } => write!(f, "TimeZone"),
            Expr::TypeType { .. } => write!(f, "Type"),
            Expr::KindType { .. } => write!(f, "Kind"),
            Expr::SortType { .. } => write!(f, "Sort"),

            // Lambda. The binder annotation stops below arrow precedence, so
            // the lambda's own `->` is not swallowed by `A -> B` type sugar.
            Expr::Lambda { binder, body, .. } => {
                write!(f, "\\{}", binder.name)?;
                if let Some(ty) = &binder.declared_type {
                    write!(f, " : ")?;
                    ty.fmt_prec(Prec::Equiv, f)?;
                }
                write!(f, " -> ")?;
                body.fmt_prec(Prec::Lowest, f)
            }

            // Application: the argument is an import-expression
            Expr::App { func, arg, .. } => {
                func.fmt_prec(Prec::App, f)?;
                write!(f, " ")?;
                arg.fmt_prec(Prec::Completion, f)
            }

            // Let. The annotation belongs to the binder, not to the value:
            // `let x : T = v in e` and `let x = (v : T) in e` are different
            // trees.
            Expr::Let {
                binder,
                value,
                body,
                ..
            } => {
                write!(f, "let {}", binder.name)?;
                if let Some(ty) = &binder.declared_type {
                    write!(f, " : ")?;
                    ty.fmt_prec(Prec::Lowest, f)?;
                }
                write!(f, " = ")?;
                value.fmt_prec(Prec::Lowest, f)?;
                write!(f, " in ")?;
                body.fmt_prec(Prec::Lowest, f)
            }

            // If
            Expr::If {
                condition,
                then_branch,
                else_branch,
                ..
            } => {
                write!(f, "if ")?;
                condition.fmt_prec(Prec::Lowest, f)?;
                write!(f, " then ")?;
                then_branch.fmt_prec(Prec::Lowest, f)?;
                write!(f, " else ")?;
                else_branch.fmt_prec(Prec::Lowest, f)
            }

            // Annotations
            Expr::Annot {
                expr,
                type_annotation,
                ..
            } => {
                write!(f, "(")?;
                expr.fmt_prec(Prec::Lowest, f)?;
                write!(f, " : ")?;
                type_annotation.fmt_prec(Prec::Lowest, f)?;
                write!(f, ")")
            }
            // `assert : e : t` re-parses as `assert : (e : t)`, so `e` must
            // stop below the annotation
            Expr::Assert {
                expr,
                type_annotation,
                ..
            } => {
                write!(f, "assert : ")?;
                expr.fmt_prec(Prec::Equiv, f)?;
                write!(f, " : ")?;
                type_annotation.fmt_prec(Prec::Lowest, f)
            }
            Expr::AssertEquiv { left, right, .. } => {
                write!(f, "assert : ")?;
                fmt_binary(left, "≡", right, Prec::Equiv, f)
            }

            // Forall. An anonymous binder is arrow sugar: the reference
            // printer emits `Natural -> b`, not `forall _ : Natural -> b`.
            // The domain of an arrow is an operator-expression, so it stops
            // below `->`; a named binder's type is a full expression.
            Expr::Forall { binder, body, .. } => {
                match &binder.declared_type {
                    Some(ty) if binder.name.as_ref() == ANON_BINDER => {
                        ty.fmt_prec(Prec::Equiv, f)?;
                        write!(f, " -> ")?;
                    }
                    ty => {
                        write!(f, "forall ({}", binder.name)?;
                        if let Some(ty) = ty {
                            write!(f, " : ")?;
                            ty.fmt_prec(Prec::Lowest, f)?;
                        }
                        write!(f, ") -> ")?;
                    }
                }
                body.fmt_prec(Prec::Lowest, f)
            }

            // Combine
            Expr::Combine { left, right, .. } => fmt_binary(left, "∧", right, Prec::Combine, f),

            // Merge (keyword)
            Expr::Merge {
                handlers,
                union,
                annot,
                ..
            } => {
                write!(f, "merge ")?;
                handlers.fmt_prec(Prec::Completion, f)?;
                write!(f, " ")?;
                union.fmt_prec(Prec::Completion, f)?;
                if let Some(ty) = annot {
                    write!(f, " : ")?;
                    ty.fmt_prec(Prec::Lowest, f)?;
                }
                Ok(())
            }

            // toMap
            Expr::ToMap { record, annot, .. } => {
                write!(f, "toMap ")?;
                record.fmt_prec(Prec::Completion, f)?;
                if let Some(ty) = annot {
                    write!(f, " : ")?;
                    ty.fmt_prec(Prec::Lowest, f)?;
                }
                Ok(())
            }

            // Records. A field whose value is a record literal is printed in
            // dotted form (`b.c = 10`) when the record has more than one
            // field — matching the reference pretty-printer's output.
            Expr::Record { fields, .. } => {
                write!(f, "{{ ")?;
                for (i, (name, value)) in fields.iter().enumerate() {
                    if i > 0 {
                        write!(f, ", ")?;
                    }
                    if fields.len() > 1 {
                        write!(f, "{}", dotted_field(name, value))?;
                    } else {
                        write!(f, "{} = ", name)?;
                        value.fmt_prec(Prec::Lowest, f)?;
                    }
                }
                write!(f, " }}")
            }
            Expr::EmptyRecord { .. } => write!(f, "{{=}}"),
            Expr::RecordType { fields, .. } => {
                if fields.is_empty() {
                    return write!(f, "{{}}");
                }
                write!(f, "{{ ")?;
                for (i, (name, ty)) in fields.iter().enumerate() {
                    if i > 0 {
                        write!(f, ", ")?;
                    }
                    write!(f, "{} : ", name)?;
                    ty.fmt_prec(Prec::Lowest, f)?;
                }
                write!(f, " }}")
            }

            // Field access
            Expr::FieldAccess { record, field, .. } => {
                fmt_projection_record(record, f)?;
                write!(f, ".{}", field)
            }

            // Projections
            Expr::ProjectByLabels { record, fields, .. } => {
                fmt_projection_record(record, f)?;
                write!(f, ".{{ ")?;
                for (i, field) in fields.iter().enumerate() {
                    if i > 0 {
                        write!(f, ", ")?;
                    }
                    write!(f, "{}", field)?;
                }
                write!(f, " }}")
            }
            Expr::ProjectByType {
                record, selector, ..
            } => {
                fmt_projection_record(record, f)?;
                write!(f, ".(")?;
                selector.fmt_prec(Prec::Lowest, f)?;
                write!(f, ")")
            }

            // Field modification. `with-expression` takes an import-expression
            // on the left and chains left-associatively, so a nested `with`
            // needs no parentheses.
            Expr::FieldModification {
                record,
                path,
                value,
                ..
            } => {
                let record_parent = match &**record {
                    Expr::FieldModification { .. } => Prec::Lowest,
                    _ => Prec::Completion,
                };
                record.fmt_prec(record_parent, f)?;
                write!(f, " with ")?;
                for (i, c) in path.iter().enumerate() {
                    if i > 0 {
                        write!(f, ".")?;
                    }
                    write!(f, "{}", c)?;
                }
                write!(f, " = ")?;
                value.fmt_prec(Prec::Equiv, f)
            }

            // Lists
            Expr::ListLiteral { elems, .. } => {
                write!(f, "[")?;
                for (i, elem) in elems.iter().enumerate() {
                    if i > 0 {
                        write!(f, ", ")?;
                    }
                    elem.fmt_prec(Prec::Lowest, f)?;
                }
                write!(f, "]")
            }
            Expr::EmptyList { annot: ty, .. } => {
                write!(f, "[] : ")?;
                // A parsed annotation is the whole `List T`; a normalized one
                // is the `ListType` wrapper, whose element type follows `List`
                match &**ty {
                    Expr::ListType { elem_type: e, .. } => {
                        write!(f, "{} ", BUILTIN_LIST)?;
                        e.fmt_prec(Prec::Completion, f)
                    }
                    _ => ty.fmt_prec(Prec::Lowest, f),
                }
            }
            Expr::ListType { elem_type: ty, .. } => fmt_head_arg(BUILTIN_LIST, ty, f),
            Expr::ListAppend { list, element, .. } => {
                fmt_binary(list, "#", element, Prec::ListAppend, f)
            }

            // Optional
            Expr::OptionalSome { value, .. } => fmt_head_arg("Some", value, f),
            Expr::OptionalNone { elem_type: ty, .. } => fmt_head_arg(BUILTIN_NONE, ty, f),
            Expr::OptionalType { elem_type: ty, .. } => fmt_head_arg(BUILTIN_OPTIONAL, ty, f),

            // Union
            Expr::UnionLiteral {
                constructor,
                value,
                union_type,
                ..
            } => {
                union_type.fmt_prec(Prec::Atom, f)?;
                write!(f, ".{}", constructor)?;
                if let Some(v) = value {
                    write!(f, " ")?;
                    v.fmt_prec(Prec::Completion, f)?;
                }
                Ok(())
            }
            Expr::UnionType { alts, .. } => {
                write!(f, "<")?;
                for (i, (name, ty)) in alts.iter().enumerate() {
                    if i > 0 {
                        write!(f, " | ")?;
                    }
                    write!(f, "{}", name)?;
                    if let Some(t) = ty {
                        write!(f, " : ")?;
                        // `>` closes the union, so a top-level `>` operator has
                        // to be parenthesized to survive the round trip
                        let parent = if matches!(&**t, Expr::Greater { .. }) {
                            Prec::Compare.tighter()
                        } else {
                            Prec::Lowest
                        };
                        t.fmt_prec(parent, f)?;
                    }
                }
                write!(f, ">")
            }

            // Type operators
            Expr::CombineTypes { left, right, .. } => {
                fmt_binary(left, "⩓", right, Prec::CombineTypes, f)
            }
            Expr::TypeEquiv { left, right, .. } => fmt_binary(left, "≡", right, Prec::Equiv, f),
            Expr::TypeApp { tycon, arg, .. } => {
                tycon.fmt_prec(Prec::App, f)?;
                write!(f, " ")?;
                arg.fmt_prec(Prec::Completion, f)
            }

            // Imports
            Expr::Import { import: imp, .. } => {
                write!(f, "{}", imp.kind)?;
                if let Some(headers) = &imp.headers {
                    write!(f, " using ({})", headers)?;
                }
                if let Some(hash) = &imp.hash {
                    write!(f, " sha256:{}", hash)?;
                }
                if let Some(mode) = &imp.mode {
                    write!(f, " as {}", mode)?;
                }
                Ok(())
            }
            Expr::ImportAlt { left, right, .. } => fmt_binary(left, "?", right, Prec::ImportAlt, f),

            // Boolean operators
            Expr::And { left, right, .. } => fmt_binary(left, "&&", right, Prec::And, f),
            Expr::Or { left, right, .. } => fmt_binary(left, "||", right, Prec::Or, f),
            Expr::Not { operand, .. } => {
                write!(f, "!")?;
                operand.fmt_prec(Prec::App, f)
            }

            // Comparison
            Expr::Equal { left, right, .. } => fmt_binary(left, "==", right, Prec::Equal, f),
            Expr::NotEqual { left, right, .. } => fmt_binary(left, "!=", right, Prec::NotEqual, f),
            Expr::Less { left, right, .. } => fmt_binary(left, "<", right, Prec::Compare, f),
            Expr::LessOrEqual { left, right, .. } => {
                fmt_binary(left, "<=", right, Prec::Compare, f)
            }
            Expr::Greater { left, right, .. } => fmt_binary(left, ">", right, Prec::Compare, f),
            Expr::GreaterOrEqual { left, right, .. } => {
                fmt_binary(left, ">=", right, Prec::Compare, f)
            }

            // Arithmetic
            Expr::Add { left, right, .. } => fmt_binary(left, "+", right, Prec::Plus, f),
            Expr::Subtract { left, right, .. } => fmt_binary(left, "-", right, Prec::Plus, f),
            Expr::Multiply { left, right, .. } => fmt_binary(left, "*", right, Prec::Times, f),
            Expr::Divide { left, right, .. } => fmt_binary(left, "/", right, Prec::Times, f),
            Expr::Modulo { left, right, .. } => fmt_binary(left, "%", right, Prec::Times, f),

            // Text
            Expr::TextConcat { left, right, .. } => {
                fmt_binary(left, "++", right, Prec::TextAppend, f)
            }

            // String interpolation
            Expr::InterpolatedText { parts, .. } => {
                write!(f, "\"")?;
                for part in parts {
                    write!(f, "{}", part)?;
                }
                write!(f, "\"")
            }

            // Prefer
            Expr::Prefer { left, right, .. } => fmt_binary(left, "//", right, Prec::Prefer, f),
        }
    }
}

impl Expr {
    /// The source location of this expression.
    pub fn sloc(&self) -> SLoc {
        match self {
            Expr::Natural { sloc, .. }
            | Expr::Integer { sloc, .. }
            | Expr::Double { sloc, .. }
            | Expr::Bool { sloc, .. }
            | Expr::Text { sloc, .. }
            | Expr::TimeLit { sloc, .. }
            | Expr::DateLit { sloc, .. }
            | Expr::TimeZoneLit { sloc, .. }
            | Expr::DateTimeLit { sloc, .. }
            | Expr::Var { sloc, .. }
            | Expr::Builtin { sloc, .. }
            | Expr::NaturalType { sloc }
            | Expr::IntegerType { sloc }
            | Expr::DoubleType { sloc }
            | Expr::BoolType { sloc }
            | Expr::TextType { sloc }
            | Expr::BytesType { sloc }
            | Expr::TimeType { sloc }
            | Expr::DateType { sloc }
            | Expr::TimeZoneType { sloc }
            | Expr::TypeType { sloc }
            | Expr::KindType { sloc }
            | Expr::SortType { sloc }
            | Expr::Lambda { sloc, .. }
            | Expr::App { sloc, .. }
            | Expr::Let { sloc, .. }
            | Expr::If { sloc, .. }
            | Expr::Annot { sloc, .. }
            | Expr::Assert { sloc, .. }
            | Expr::AssertEquiv { sloc, .. }
            | Expr::Forall { sloc, .. }
            | Expr::Combine { sloc, .. }
            | Expr::Merge { sloc, .. }
            | Expr::ToMap { sloc, .. }
            | Expr::Record { sloc, .. }
            | Expr::EmptyRecord { sloc }
            | Expr::RecordType { sloc, .. }
            | Expr::FieldAccess { sloc, .. }
            | Expr::ProjectByLabels { sloc, .. }
            | Expr::ProjectByType { sloc, .. }
            | Expr::FieldModification { sloc, .. }
            | Expr::ListLiteral { sloc, .. }
            | Expr::EmptyList { sloc, .. }
            | Expr::ListType { sloc, .. }
            | Expr::ListAppend { sloc, .. }
            | Expr::OptionalSome { sloc, .. }
            | Expr::OptionalNone { sloc, .. }
            | Expr::OptionalType { sloc, .. }
            | Expr::UnionLiteral { sloc, .. }
            | Expr::UnionType { sloc, .. }
            | Expr::CombineTypes { sloc, .. }
            | Expr::TypeEquiv { sloc, .. }
            | Expr::Prefer { sloc, .. }
            | Expr::TypeApp { sloc, .. }
            | Expr::Import { sloc, .. }
            | Expr::ImportAlt { sloc, .. }
            | Expr::And { sloc, .. }
            | Expr::Or { sloc, .. }
            | Expr::Not { sloc, .. }
            | Expr::Equal { sloc, .. }
            | Expr::NotEqual { sloc, .. }
            | Expr::Less { sloc, .. }
            | Expr::LessOrEqual { sloc, .. }
            | Expr::Greater { sloc, .. }
            | Expr::GreaterOrEqual { sloc, .. }
            | Expr::Add { sloc, .. }
            | Expr::Subtract { sloc, .. }
            | Expr::Multiply { sloc, .. }
            | Expr::Divide { sloc, .. }
            | Expr::Modulo { sloc, .. }
            | Expr::TextConcat { sloc, .. }
            | Expr::InterpolatedText { sloc, .. }
            | Expr::Bytes { sloc, .. }
            | Expr::Map { sloc, .. } => sloc.clone(),
        }
    }

    /// Rebuild this expression with a different source location, moving every
    /// payload field across unchanged.
    pub fn with_sloc(self, sloc: SLoc) -> Self {
        match self {
            Expr::Natural { value, .. } => Expr::Natural { value, sloc },
            Expr::Integer { value, .. } => Expr::Integer { value, sloc },
            Expr::Double { value, .. } => Expr::Double { value, sloc },
            Expr::Bool { value, .. } => Expr::Bool { value, sloc },
            Expr::Text { value, .. } => Expr::Text { value, sloc },
            Expr::TimeLit { value, .. } => Expr::TimeLit { value, sloc },
            Expr::DateLit { value, .. } => Expr::DateLit { value, sloc },
            Expr::TimeZoneLit { value, .. } => Expr::TimeZoneLit { value, sloc },
            Expr::DateTimeLit { value, .. } => Expr::DateTimeLit { value, sloc },
            Expr::Var { var, .. } => Expr::Var { var, sloc },
            Expr::Builtin { name, .. } => Expr::Builtin { name, sloc },
            Expr::NaturalType { .. } => Expr::NaturalType { sloc },
            Expr::IntegerType { .. } => Expr::IntegerType { sloc },
            Expr::DoubleType { .. } => Expr::DoubleType { sloc },
            Expr::BoolType { .. } => Expr::BoolType { sloc },
            Expr::TextType { .. } => Expr::TextType { sloc },
            Expr::BytesType { .. } => Expr::BytesType { sloc },
            Expr::TimeType { .. } => Expr::TimeType { sloc },
            Expr::DateType { .. } => Expr::DateType { sloc },
            Expr::TimeZoneType { .. } => Expr::TimeZoneType { sloc },
            Expr::TypeType { .. } => Expr::TypeType { sloc },
            Expr::KindType { .. } => Expr::KindType { sloc },
            Expr::SortType { .. } => Expr::SortType { sloc },
            Expr::Lambda { binder, body, .. } => Expr::Lambda { binder, body, sloc },
            Expr::App { func, arg, .. } => Expr::App { func, arg, sloc },
            Expr::Let {
                binder,
                value,
                body,
                ..
            } => Expr::Let {
                binder,
                value,
                body,
                sloc,
            },
            Expr::If {
                condition,
                then_branch,
                else_branch,
                ..
            } => Expr::If {
                condition,
                then_branch,
                else_branch,
                sloc,
            },
            Expr::Annot {
                expr,
                type_annotation,
                ..
            } => Expr::Annot {
                expr,
                type_annotation,
                sloc,
            },
            Expr::Assert {
                expr,
                type_annotation,
                ..
            } => Expr::Assert {
                expr,
                type_annotation,
                sloc,
            },
            Expr::AssertEquiv { left, right, .. } => Expr::AssertEquiv { left, right, sloc },
            Expr::Forall { binder, body, .. } => Expr::Forall { binder, body, sloc },
            Expr::Combine { left, right, .. } => Expr::Combine { left, right, sloc },
            Expr::Merge {
                handlers,
                union,
                annot,
                ..
            } => Expr::Merge {
                handlers,
                union,
                annot,
                sloc,
            },
            Expr::ToMap { record, annot, .. } => Expr::ToMap {
                record,
                annot,
                sloc,
            },
            Expr::Record { fields, .. } => Expr::Record { fields, sloc },
            Expr::EmptyRecord { .. } => Expr::EmptyRecord { sloc },
            Expr::RecordType { fields, .. } => Expr::RecordType { fields, sloc },
            Expr::FieldAccess { record, field, .. } => Expr::FieldAccess {
                record,
                field,
                sloc,
            },
            Expr::ProjectByLabels { record, fields, .. } => Expr::ProjectByLabels {
                record,
                fields,
                sloc,
            },
            Expr::ProjectByType {
                record, selector, ..
            } => Expr::ProjectByType {
                record,
                selector,
                sloc,
            },
            Expr::FieldModification {
                record,
                path,
                value,
                ..
            } => Expr::FieldModification {
                record,
                path,
                value,
                sloc,
            },
            Expr::ListLiteral { elems, .. } => Expr::ListLiteral { elems, sloc },
            Expr::EmptyList { annot, .. } => Expr::EmptyList { annot, sloc },
            Expr::ListType { elem_type, .. } => Expr::ListType { elem_type, sloc },
            Expr::ListAppend { list, element, .. } => Expr::ListAppend {
                list,
                element,
                sloc,
            },
            Expr::OptionalSome { value, .. } => Expr::OptionalSome { value, sloc },
            Expr::OptionalNone { elem_type, .. } => Expr::OptionalNone { elem_type, sloc },
            Expr::OptionalType { elem_type, .. } => Expr::OptionalType { elem_type, sloc },
            Expr::UnionLiteral {
                constructor,
                value,
                union_type,
                ..
            } => Expr::UnionLiteral {
                constructor,
                value,
                union_type,
                sloc,
            },
            Expr::UnionType { alts, .. } => Expr::UnionType { alts, sloc },
            Expr::CombineTypes { left, right, .. } => Expr::CombineTypes { left, right, sloc },
            Expr::TypeEquiv { left, right, .. } => Expr::TypeEquiv { left, right, sloc },
            Expr::Prefer { left, right, .. } => Expr::Prefer { left, right, sloc },
            Expr::TypeApp { tycon, arg, .. } => Expr::TypeApp { tycon, arg, sloc },
            Expr::Import { import, .. } => Expr::Import { import, sloc },
            Expr::ImportAlt { left, right, .. } => Expr::ImportAlt { left, right, sloc },
            Expr::And { left, right, .. } => Expr::And { left, right, sloc },
            Expr::Or { left, right, .. } => Expr::Or { left, right, sloc },
            Expr::Not { operand, .. } => Expr::Not { operand, sloc },
            Expr::Equal { left, right, .. } => Expr::Equal { left, right, sloc },
            Expr::NotEqual { left, right, .. } => Expr::NotEqual { left, right, sloc },
            Expr::Less { left, right, .. } => Expr::Less { left, right, sloc },
            Expr::LessOrEqual { left, right, .. } => Expr::LessOrEqual { left, right, sloc },
            Expr::Greater { left, right, .. } => Expr::Greater { left, right, sloc },
            Expr::GreaterOrEqual { left, right, .. } => Expr::GreaterOrEqual { left, right, sloc },
            Expr::Add { left, right, .. } => Expr::Add { left, right, sloc },
            Expr::Subtract { left, right, .. } => Expr::Subtract { left, right, sloc },
            Expr::Multiply { left, right, .. } => Expr::Multiply { left, right, sloc },
            Expr::Divide { left, right, .. } => Expr::Divide { left, right, sloc },
            Expr::Modulo { left, right, .. } => Expr::Modulo { left, right, sloc },
            Expr::TextConcat { left, right, .. } => Expr::TextConcat { left, right, sloc },
            Expr::InterpolatedText { parts, .. } => Expr::InterpolatedText { parts, sloc },
            Expr::Bytes { value, .. } => Expr::Bytes { value, sloc },
            Expr::Map { map, .. } => Expr::Map { map, sloc },
        }
    }

    pub fn natural(value: u64, sloc: SLoc) -> Self {
        Expr::Natural { value, sloc }
    }

    pub fn integer(value: i64, sloc: SLoc) -> Self {
        Expr::Integer { value, sloc }
    }

    pub fn double(value: f64, sloc: SLoc) -> Self {
        Expr::Double { value, sloc }
    }

    pub fn bool(value: bool, sloc: SLoc) -> Self {
        Expr::Bool { value, sloc }
    }

    pub fn text(value: Rc<str>, sloc: SLoc) -> Self {
        Expr::Text { value, sloc }
    }

    /// A free variable (no binder); bound variables are built by the parser
    /// with a proper `Var` including its def link.
    pub fn var(name: Rc<str>, sloc: SLoc) -> Self {
        Expr::Var {
            var: Var::free(name),
            sloc,
        }
    }

    /// A lambda; the annotation (if any) lives in `binder.declared_type`
    pub fn lambda(binder: Rc<VarDef>, body: Rc<Expr>, sloc: SLoc) -> Self {
        Expr::Lambda { binder, body, sloc }
    }

    pub fn app(func: Expr, arg: Expr, sloc: SLoc) -> Self {
        Expr::App {
            func: Rc::new(func),
            arg: Rc::new(arg),
            sloc,
        }
    }

    /// A let binding; the annotation (if any) lives in `binder.declared_type`,
    /// the bound value is shared with `binder.value`.
    pub fn let_binding(binder: Rc<VarDef>, value: Rc<Expr>, body: Expr, sloc: SLoc) -> Self {
        Expr::Let {
            binder,
            value,
            body: Rc::new(body),
            sloc,
        }
    }

    pub fn if_then_else(condition: Expr, then_branch: Expr, else_branch: Expr, sloc: SLoc) -> Self {
        Expr::If {
            condition: Rc::new(condition),
            then_branch: Rc::new(then_branch),
            else_branch: Rc::new(else_branch),
            sloc,
        }
    }

    pub fn annot(expr: Expr, type_annotation: Expr, sloc: SLoc) -> Self {
        Expr::Annot {
            expr: Rc::new(expr),
            type_annotation: Rc::new(type_annotation),
            sloc,
        }
    }

    pub fn record(fields: Vec<(Rc<str>, Rc<Expr>)>, sloc: SLoc) -> Self {
        Expr::Record { fields, sloc }
    }

    pub fn field_access(record: Expr, field: Rc<str>, sloc: SLoc) -> Self {
        Expr::FieldAccess {
            record: Rc::new(record),
            field,
            sloc,
        }
    }

    /// `record with path = value`
    pub fn field_modification(
        record: Expr,
        path: Vec<PathComponent>,
        value: Expr,
        sloc: SLoc,
    ) -> Self {
        Expr::FieldModification {
            record: Rc::new(record),
            path,
            value: Rc::new(value),
            sloc,
        }
    }

    /// A forall; the annotation (if any) lives in `binder.declared_type`
    pub fn forall(binder: Rc<VarDef>, body: Expr, sloc: SLoc) -> Self {
        Expr::Forall {
            binder,
            body: Rc::new(body),
            sloc,
        }
    }

    pub fn import(import: ImportExpr, sloc: SLoc) -> Self {
        Expr::Import { import, sloc }
    }

    pub fn import_alt(left: Expr, right: Expr, sloc: SLoc) -> Self {
        Expr::ImportAlt {
            left: Rc::new(left),
            right: Rc::new(right),
            sloc,
        }
    }

    pub fn binary_op(op: BinaryOp, left: Expr, right: Expr, sloc: SLoc) -> Self {
        let (left, right) = (Rc::new(left), Rc::new(right));
        match op {
            BinaryOp::And => Expr::And { left, right, sloc },
            BinaryOp::Or => Expr::Or { left, right, sloc },
            BinaryOp::Equal => Expr::Equal { left, right, sloc },
            BinaryOp::NotEqual => Expr::NotEqual { left, right, sloc },
            BinaryOp::Less => Expr::Less { left, right, sloc },
            BinaryOp::LessOrEqual => Expr::LessOrEqual { left, right, sloc },
            BinaryOp::Greater => Expr::Greater { left, right, sloc },
            BinaryOp::GreaterOrEqual => Expr::GreaterOrEqual { left, right, sloc },
            BinaryOp::Add => Expr::Add { left, right, sloc },
            BinaryOp::Subtract => Expr::Subtract { left, right, sloc },
            BinaryOp::Multiply => Expr::Multiply { left, right, sloc },
            BinaryOp::Divide => Expr::Divide { left, right, sloc },
            BinaryOp::Modulo => Expr::Modulo { left, right, sloc },
            BinaryOp::Concat => Expr::TextConcat { left, right, sloc },
            BinaryOp::ListAppend => Expr::ListAppend {
                list: left,
                element: right,
                sloc,
            },
            BinaryOp::Combine => Expr::Combine { left, right, sloc },
            BinaryOp::Prefer => Expr::Prefer { left, right, sloc },
            BinaryOp::CombineTypes => Expr::CombineTypes { left, right, sloc },
            BinaryOp::TypeEquiv => Expr::TypeEquiv { left, right, sloc },
            BinaryOp::ImportAlt => Expr::ImportAlt { left, right, sloc },
        }
    }

    pub fn unary_op(op: UnaryOp, operand: Expr, sloc: SLoc) -> Self {
        match op {
            UnaryOp::Not => Expr::Not {
                operand: Rc::new(operand),
                sloc,
            },
        }
    }
}

/// Binary operators for convenience
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BinaryOp {
    And,
    Or,
    Equal,
    NotEqual,
    Less,
    LessOrEqual,
    Greater,
    GreaterOrEqual,
    Add,
    Subtract,
    Multiply,
    Divide,
    Modulo,
    Concat,
    ListAppend,
    Combine,
    Prefer,
    CombineTypes,
    TypeEquiv,
    ImportAlt,
}

/// Unary operators
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UnaryOp {
    Not,
}

/// A binary operator: the token that introduces it and the node it builds.
struct BinOp {
    tok: Tok,
    kind: BinaryOp,
}

const fn binop(tok: Tok, kind: BinaryOp) -> BinOp {
    BinOp { tok, kind }
}

/// Binary-operator precedence levels, loosest first, following the standard's
/// `operator-expression` chain. `-`, `/`, `%` and the ordering comparisons are
/// dhallx extensions, placed with their arithmetic kin.
const BIN_OP_LEVELS: &[&[BinOp]] = &[
    &[binop(Tok::Equiv, BinaryOp::TypeEquiv)],
    &[binop(Tok::ImportAlt, BinaryOp::ImportAlt)],
    &[binop(Tok::LogicalOr, BinaryOp::Or)],
    &[
        binop(Tok::Less, BinaryOp::Less),
        binop(Tok::LessOrEqual, BinaryOp::LessOrEqual),
        binop(Tok::Greater, BinaryOp::Greater),
        binop(Tok::GreaterOrEqual, BinaryOp::GreaterOrEqual),
    ],
    &[
        binop(Tok::Plus, BinaryOp::Add),
        binop(Tok::Minus, BinaryOp::Subtract),
    ],
    &[binop(Tok::Concat, BinaryOp::Concat)],
    &[binop(Tok::ListAppend, BinaryOp::ListAppend)],
    &[binop(Tok::LogicalAnd, BinaryOp::And)],
    &[binop(Tok::Combine, BinaryOp::Combine)],
    &[binop(Tok::Prefer, BinaryOp::Prefer)],
    &[binop(Tok::CombineTypes, BinaryOp::CombineTypes)],
    &[
        binop(Tok::Multiply, BinaryOp::Multiply),
        binop(Tok::Divide, BinaryOp::Divide),
        binop(Tok::Modulo, BinaryOp::Modulo),
    ],
    &[binop(Tok::Equal, BinaryOp::Equal)],
    &[binop(Tok::NotEqual, BinaryOp::NotEqual)],
];

/// Recursive-descent parser; holds a Lexer directly (fused Parser/ParseState).
pub struct Parser {
    lexer: Lexer,
    current: Option<(SLoc, Tok)>,
    /// A lexer error seen while advancing; surfaced instead of a misleading
    /// "found EOF" parse error
    lex_error: Option<Error>,
    /// Location of the end-of-input token. `current` is `None` at EOF, so
    /// without this every error at the end of a file would report
    /// `<internal>:0:0` instead of the real position.
    eof_sloc: SLoc,
    /// Stack of enclosing binders, innermost last. Used to link each Var
    /// use to its definition (`Var.def`) and to compute de Bruijn indices.
    binders: Vec<Rc<VarDef>>,
    /// Set when the expression just parsed was a `with-expression`. The
    /// grammar makes `with-expression` its own alternative of `expression`,
    /// so it cannot be followed by `?` or `:` without parentheses.
    with_expr: bool,
    /// Set while parsing the head of a whole `expression`. `with` clauses may
    /// only start there: the grammar's `with-expression` takes an
    /// import-expression on the left, so `a // b with x = 1` is not
    /// `a // (b with x = 1)`.
    at_expr_top: bool,
    /// Set while parsing a union alternative, where `>` closes the union
    /// instead of being the ordering comparison. Cleared inside parentheses,
    /// where `>` is unambiguous again.
    no_gt: bool,
    /// Tokens pulled from the lexer by `peek` but not yet consumed by
    /// `advance`; `current` is always the token in front of them.
    lookahead: VecDeque<(SLoc, Tok)>,
}

impl Default for Parser {
    fn default() -> Self {
        Self::new()
    }
}

impl Parser {
    pub fn new() -> Self {
        // Create a dummy lexer - will be replaced by from_lexer or from_tokens
        Self {
            lexer: Lexer::new("<internal>", vec![]),
            current: None,
            lex_error: None,
            eof_sloc: SLoc::unknown(),
            binders: Vec::new(),
            with_expr: false,
            at_expr_top: false,
            no_gt: false,
            lookahead: VecDeque::new(),
        }
    }

    /// Create a parser from a lexer
    pub fn from_lexer(lexer: Lexer) -> Self {
        let mut parser = Self::new();
        parser.lexer = lexer;
        parser.advance();
        parser
    }

    /// Create a parser from a token vector (for testing)
    pub fn from_tokens(tokens: Vec<(SLoc, Tok)>) -> Self {
        // Create a lexer that will just iterate through the tokens
        let mut lexer = Lexer::new("<tokens>", vec![]);

        // Inject tokens into the lexer's token queue
        lexer.state.tokqueue = VecDeque::from(tokens);
        lexer.peeked = None;

        let mut parser = Self::new();
        parser.lexer = lexer;
        parser.advance();
        parser
    }

    /// Build a variable use: link to the `index`-th enclosing same-name
    /// binder, counting from the innermost. `x` is `x@0`; `x@n` in the source
    /// sets `index` directly, and substitution/shift adjust it from there.
    fn make_var_indexed(&self, name: Rc<str>, index: usize) -> Var {
        let def = self
            .binders
            .iter()
            .rev()
            .filter(|b| b.name == name)
            .nth(index)
            .cloned();
        Var { name, index, def }
    }

    /// Build a variable use for a bare name (`x`, i.e. `x@0`)
    fn make_var(&self, name: Rc<str>) -> Var {
        self.make_var_indexed(name, 0)
    }

    /// Push a binder onto the scope stack
    fn push_binder(&mut self, binder: Rc<VarDef>) {
        self.binders.push(binder);
    }

    /// Pop the innermost binder off the scope stack
    fn pop_binder(&mut self) {
        self.binders.pop();
    }

    /// Get the current token
    fn current(&self) -> Option<&Tok> {
        self.current.as_ref().map(|(_, t)| t)
    }

    /// Clone the current token if present
    fn current_cloned(&self) -> Option<Tok> {
        self.current.as_ref().map(|(_, t)| t.clone())
    }

    /// Get the current source location
    fn sloc(&self) -> SLoc {
        self.current
            .as_ref()
            .map(|(s, _)| s.clone())
            .unwrap_or_else(|| self.eof_sloc.clone())
    }

    /// Advance to the next token using the lexer's next() method. A lexer
    /// error is remembered and reported in place of the resulting EOF.
    fn advance(&mut self) {
        let next = match self.lookahead.pop_front() {
            Some(tok) => Ok(tok),
            None => self.lexer.next(),
        };
        match next {
            Ok((sloc, tok)) => {
                if tok == Tok::EndOfFile {
                    self.eof_sloc = sloc;
                    self.current = None;
                } else {
                    self.current = Some((sloc, tok));
                }
            }
            Err(e) => {
                self.current = None;
                self.lex_error = Some(e);
            }
        }
    }

    /// The token `n` places after `current` (`peek(0)` is the next token),
    /// pulling from the lexer as needed. A lexer failure is remembered like
    /// `advance` would.
    fn peek(&mut self, n: usize) -> Option<Tok> {
        while self.lookahead.len() <= n {
            match self.lexer.next() {
                Ok(tok) => self.lookahead.push_back(tok),
                Err(e) => {
                    self.lex_error = Some(e);
                    return None;
                }
            }
        }
        self.lookahead.get(n).map(|(_, t)| t.clone())
    }

    /// Take the pending lexer error, if the lexer failed
    fn take_lex_error(&mut self) -> Option<Error> {
        self.lex_error.take()
    }

    /// Expect and consume a specific token
    fn expect(&mut self, expected: Tok) -> Result<(), Error> {
        match &self.current {
            Some((sloc, t)) if *t == expected => {
                self.advance();
                Ok(())
            }
            Some((sloc, t)) => Err(Error::Parse(
                sloc.clone(),
                format!("Expected {:?}, found {:?}", expected, t),
            )),
            None => Err(self.take_lex_error().unwrap_or_else(|| {
                Error::Parse(
                    self.eof_sloc.clone(),
                    format!("Expected {:?}, found EOF", expected),
                )
            })),
        }
    }

    /// Check if current token matches and consume it
    fn consume(&mut self, expected: Tok) -> bool {
        if let Some((_, t)) = &self.current {
            if *t == expected {
                self.advance();
                return true;
            }
        }
        false
    }

    /// Get current token as identifier if it is one
    fn identifier(&self) -> Option<&Rc<str>> {
        match &self.current {
            Some((_, Tok::Id(id))) => Some(id),
            _ => None,
        }
    }

    /// Parse an expression (internal method)
    /// Parse a whole input and require that it is fully consumed. Without
    /// this, trailing tokens are silently dropped: `Natural )` would parse as
    /// `Natural`, and `a // b with x = 1` would parse as `a // b`.
    fn do_parse_file(&mut self) -> Result<Expr, Error> {
        let expr = self.do_parse_expr()?;
        if let Some(tok) = self.current_cloned() {
            return Err(Error::Parse(
                self.sloc(),
                format!("unexpected trailing token: {}", tok),
            ));
        }
        // A lexer error leaves `current` at `None`, so the trailing-token check
        // above cannot see it: `1 "unterminated` would otherwise parse as `1`.
        if let Some(err) = self.take_lex_error() {
            return Err(err);
        }
        Ok(expr)
    }

    fn do_parse_expr(&mut self) -> Result<Expr, Error> {
        // A sub-expression is a fresh `expression`, so the `with_expr` flag of
        // the enclosing one must not leak in or out: `(a with x = 1) : T` is
        // fine, `a with x = 1 : T` is not.
        let outer = core::mem::replace(&mut self.with_expr, false);
        let outer_top = core::mem::replace(&mut self.at_expr_top, true);
        let parsed = self.parse_expr_lowest();
        self.with_expr = outer;
        self.at_expr_top = outer_top;
        parsed
    }

    /// Parse expressions with lowest precedence (let, if, forall)
    fn parse_expr_lowest(&mut self) -> Result<Expr, Error> {
        // Check for let expression
        if self.current() == Some(&Tok::Let) {
            return self.parse_let();
        }

        // Check for if expression
        if self.current() == Some(&Tok::If) {
            return self.parse_if();
        }

        // Check for forall
        if self.current() == Some(&Tok::Forall) {
            return self.parse_forall();
        }

        // Check for assert
        if self.current() == Some(&Tok::Assert) {
            return self.parse_assert();
        }

        // Otherwise parse higher precedence expressions
        let mut expr = self.parse_expr_arrow()?;

        // `with` clauses are parsed at the import-expression level (see
        // `parse_expr_postfix`), because the grammar's `with-expression` takes
        // an import-expression on the left. A with-expression is a whole
        // `expression` alternative, so nothing may follow it here.
        if self.with_expr {
            return Ok(expr);
        }

        // Import alternative `l ? r`: right-associative, looser than `with`
        // but tighter than the `:` annotation (resolved by resolve_imports)
        if self.consume(Tok::ImportAlt) {
            let right = self.parse_expr_lowest()?;
            let sloc = expr.sloc();
            expr = Expr::import_alt(expr, right, sloc);
        }

        // Type annotation binds loosest of all: `e : T` wraps the whole
        // expression (e.g. `1 + 1 : Natural` annotates the sum).
        // Right-associative/nestable via recursion.
        if self.consume(Tok::Colon) {
            let ty = self.do_parse_expr()?;
            let sloc = expr.sloc();
            return Ok(Expr::annot(expr, ty, sloc));
        }

        Ok(expr)
    }

    /// One `with` path component: a label or `?` (descend into an `Optional`)
    fn parse_path_component(&mut self) -> Result<PathComponent, Error> {
        if self.consume(Tok::ImportAlt) {
            return Ok(PathComponent::DescendOptional);
        }
        self.expect_label("with path component")
            .map(PathComponent::Label)
    }

    /// Parse expressions with arrow precedence.
    ///
    /// Also handles the arrow-type sugar: `A -> B` desugars to an anonymous
    /// forall `∀(_ : A) -> B`, right-associatively.
    fn parse_expr_arrow(&mut self) -> Result<Expr, Error> {
        let expr = self.parse_expr_operator()?;

        if self.consume(Tok::Arrow) {
            let binder = VarDef::with_type(Rc::from(ANON_BINDER), expr.sloc(), Some(Rc::new(expr)));
            self.push_binder(binder.clone());
            // The ABNF's `arrow-expression` takes a whole `expression` on the
            // right, so `A -> forall (x : T) -> B` and `A -> let x = 1 in B`
            // are valid; recursing into `parse_expr_arrow` rejected both.
            let body = self.parse_expr_lowest()?;
            self.pop_binder();
            let sloc = binder.sloc.clone();
            return Ok(Expr::forall(binder, body, sloc));
        }

        Ok(expr)
    }

    /// Parse an operator expression: the binary-operator chain of
    /// `BIN_OP_LEVELS`, loosest level first.
    fn parse_expr_operator(&mut self) -> Result<Expr, Error> {
        self.parse_expr_binop(0)
    }

    /// One precedence level of the operator chain: parse the next tighter
    /// level, then fold this level's operators left-associatively.
    fn parse_expr_binop(&mut self, level: usize) -> Result<Expr, Error> {
        let Some(ops) = BIN_OP_LEVELS.get(level) else {
            return self.parse_expr_unary();
        };
        let mut expr = self.parse_expr_binop(level + 1)?;
        while let Some(op) = ops.iter().find(|op| self.current() == Some(&op.tok)) {
            // `>` closes a union type, so inside one it is not an operator
            if self.no_gt && op.tok == Tok::Greater {
                break;
            }
            self.advance();
            let right = self.parse_expr_binop(level + 1)?;
            let sloc = expr.sloc();
            expr = Expr::binary_op(op.kind, expr, right, sloc);
        }
        Ok(expr)
    }

    /// Parse unary expressions
    fn parse_expr_unary(&mut self) -> Result<Expr, Error> {
        if self.consume(Tok::LogicalNot) {
            let sloc = self.sloc();
            let operand = self.parse_expr_unary()?;
            return Ok(Expr::unary_op(UnaryOp::Not, operand, sloc));
        }

        self.parse_expr_postfix()
    }

    /// Parse a select expression: a primary followed by field accesses /
    /// projections only (no application). This is the operand level of
    /// `merge`/`toMap`, so `merge h cfg.a` is `merge h (cfg.a)`.
    fn parse_expr_select(&mut self) -> Result<Expr, Error> {
        let mut expr = self.parse_expr_primary()?;
        while self.consume(Tok::Dot) {
            let sloc = expr.sloc();
            expr = self.parse_dot_suffix(expr, sloc)?;
        }
        Ok(expr)
    }

    /// Parse one `.`-suffix onto `expr`: a field access (`.x`), a multi-field
    /// projection (`.{ x, y }`) or a projection by type (`.(s)`)
    fn parse_dot_suffix(&mut self, expr: Expr, sloc: SLoc) -> Result<Expr, Error> {
        match self.current() {
            Some(Tok::LBrace) => {
                self.advance();
                let mut fields = Vec::new();
                self.consume(Tok::Comma); // leading comma: `.{ , x }`
                while !matches!(self.current(), Some(Tok::RBrace)) {
                    fields.push(self.expect_label("projection field")?);
                    if !self.consume(Tok::Comma) {
                        break;
                    }
                }
                self.expect(Tok::RBrace)?;
                Ok(Expr::ProjectByLabels {
                    record: Rc::new(expr),
                    fields,
                    sloc,
                })
            }
            Some(Tok::LParen) => {
                self.advance();
                let selector = self.do_parse_expr()?;
                self.expect(Tok::RParen)?;
                Ok(Expr::ProjectByType {
                    record: Rc::new(expr),
                    selector: Rc::new(selector),
                    sloc,
                })
            }
            _ => {
                let field = self.expect_label("field name")?;
                Ok(Expr::field_access(expr, field, sloc))
            }
        }
    }

    /// Parse postfix expressions (application, `with`, annotations, etc.)
    fn parse_expr_postfix(&mut self) -> Result<Expr, Error> {
        let mut expr = self.parse_expr_completion()?;

        // `with` clauses. The grammar's `with-expression` is
        // `import-expression 1*(with with-clause)`, so they can only start a
        // whole `expression`: `a // b with x = 1` and `f a with x = 1` leave
        // the `with` trailing, which the top-level EOF check rejects.
        let top = core::mem::replace(&mut self.at_expr_top, false);
        if top && self.current() == Some(&Tok::With) {
            while self.consume(Tok::With) {
                let mut path = vec![self.parse_path_component()?];
                while self.consume(Tok::Dot) {
                    path.push(self.parse_path_component()?);
                }
                self.expect(Tok::Assign)?;
                let value = self.parse_expr_operator()?;
                let sloc = expr.sloc();
                expr = Expr::field_modification(expr, path, value, sloc);
            }
            self.with_expr = true;
            return Ok(expr);
        }

        // Handle application (left associative); the argument is an
        // import-expression, so field access binds tighter: `f x.y` is
        // `f (x.y)`, not `(f x).y`
        while self.is_expr_primary() {
            let arg = self.parse_expr_completion()?;
            let sloc = expr.sloc();
            expr = Expr::app(expr, arg, sloc);
        }

        Ok(expr)
    }

    /// Parse a completion expression: `T::r` desugars to
    /// `(T.default ⫽ r) : T.Type`, per the standard.
    fn parse_expr_completion(&mut self) -> Result<Expr, Error> {
        let expr = self.parse_expr_select()?;
        if !self.consume(Tok::DoubleColon) {
            return Ok(expr);
        }
        let sloc = expr.sloc();
        let right = self.parse_expr_select()?;
        let default = Expr::field_access(expr.clone(), Rc::from(COMPLETION_DEFAULT), sloc.clone());
        let ty = Expr::field_access(expr, Rc::from(COMPLETION_TYPE), sloc.clone());
        Ok(Expr::annot(
            Expr::Prefer {
                left: Rc::new(default),
                right: Rc::new(right),
                sloc: sloc.clone(),
            },
            ty,
            sloc,
        ))
    }

    /// Check if current token starts a primary expression
    fn is_expr_primary(&mut self) -> bool {
        if self.current() == Some(&Tok::Less) {
            return self.starts_union_type();
        }
        matches!(
            self.current(),
            Some(
                Tok::Id(_)
                    | Tok::StrLit(_)
                    | Tok::StrLitMl(_)
                    | Tok::InterpolationStart
                    | Tok::NaturalLit(_)
                    | Tok::IntegerLit(_)
                    | Tok::DoubleLit(_)
                    | Tok::BoolLit(_)
                    | Tok::TimeLit(_)
                    | Tok::DateLit(_)
                    | Tok::TimeZoneLit(_)
                    | Tok::DateTimeLit(_)
                    | Tok::TimeTzLit(_)
                    | Tok::True
                    | Tok::False
                    | Tok::Lambda
                    | Tok::Backslash
                    | Tok::Some
                    | Tok::None
                    | Tok::Merge
                    | Tok::ToMap
                    | Tok::LParen
                    | Tok::LBracket
                    | Tok::LBrace
                    | Tok::ImportPath(_)
                    | Tok::EnvImport(_)
                    | Tok::Missing
            )
        )
    }

    /// Does the `<` at the current position open a union type rather than the
    /// ordering comparison? A union needs a label followed by `:`, `|`, `>` or
    /// `=`, or an immediate `>`/`|` (empty union, leading delimiter). Anything
    /// else is a comparison, which the reference grammar rejects — so this
    /// lookahead only ever accepts inputs `dhall` itself would not.
    fn starts_union_type(&mut self) -> bool {
        match self.peek(0) {
            Some(Tok::Greater) | Some(Tok::VBar) => true,
            Some(Tok::Id(_)) | Some(Tok::None) | Some(Tok::Some) => matches!(
                self.peek(1),
                Some(Tok::Colon) | Some(Tok::VBar) | Some(Tok::Greater) | Some(Tok::Assign)
            ),
            _ => false,
        }
    }

    /// Build an import node from its kind, then attach postfix modifiers:
    /// `sha256:…` hash and `as Text|Bytes|Location` mode.
    fn parse_import(&mut self, kind: ImportKind, sloc: SLoc) -> Result<Expr, Error> {
        let mut import = ImportExpr {
            kind,
            hash: None,
            mode: None,
            headers: None,
        };
        loop {
            match self.current_cloned() {
                Some(Tok::ImportHash(h)) => {
                    self.advance();
                    import.hash = Some(h);
                }
                Some(Tok::Id(name)) if name.as_ref() == USING_KEYWORD => {
                    self.advance();
                    import.headers = Some(Rc::new(self.do_parse_expr()?));
                }
                Some(Tok::As) => {
                    self.advance();
                    let mode = match self.identifier().map(|s| s.as_ref()) {
                        Some("Text") => ImportMode::Text,
                        Some("Bytes") => ImportMode::Bytes,
                        Some("Location") => ImportMode::Location,
                        other => {
                            return Err(Error::Parse(
                                self.sloc(),
                                format!(
                                    "expected Text, Bytes or Location after `as`, found {:?}",
                                    other
                                ),
                            ))
                        }
                    };
                    self.advance();
                    import.mode = Some(mode);
                }
                _ => break,
            }
        }
        Ok(Expr::import(import, sloc))
    }

    /// Parse primary expressions (literals, variables, parenthesized, etc.)
    fn parse_expr_primary(&mut self) -> Result<Expr, Error> {
        let sloc = self.sloc();
        let current = self.current_cloned();

        // Handle negative numeric literals
        if let Some(Tok::Minus) = current {
            self.advance();
            let next = self.current_cloned();
            match &next {
                Some(Tok::NaturalLit(n)) => {
                    self.advance();
                    return Ok(Expr::integer(-(*n as i64), sloc));
                }
                Some(Tok::IntegerLit(n)) => {
                    self.advance();
                    return Ok(Expr::integer(-n, sloc));
                }
                Some(Tok::DoubleLit(n)) => {
                    self.advance();
                    return Ok(Expr::double(-n, sloc));
                }
                _ => {
                    // Not a negative literal, put the minus back and continue
                    // This shouldn't happen since we advanced, but let's handle it
                    return Err(Error::Parse(
                        sloc,
                        "Expected numeric literal after -".to_string(),
                    ));
                }
            }
        }

        match &current {
            Some(Tok::NaturalLit(n)) => {
                self.advance();
                Ok(Expr::natural(*n, sloc))
            }
            Some(Tok::IntegerLit(n)) => {
                self.advance();
                Ok(Expr::integer(*n, sloc))
            }
            Some(Tok::BytesLit(h)) => {
                self.advance();
                Ok(Expr::Bytes {
                    value: h.clone(),
                    sloc,
                })
            }
            Some(Tok::DoubleLit(n)) => {
                self.advance();
                Ok(Expr::double(*n, sloc))
            }
            Some(Tok::BoolLit(b)) => {
                self.advance();
                Ok(Expr::bool(*b, sloc))
            }
            Some(Tok::TimeLit(t)) => {
                self.advance();
                Ok(Expr::TimeLit {
                    value: t.clone(),
                    sloc,
                })
            }
            Some(Tok::DateLit(d)) => {
                self.advance();
                Ok(Expr::DateLit {
                    value: d.clone(),
                    sloc,
                })
            }
            Some(Tok::TimeZoneLit(z)) => {
                self.advance();
                Ok(Expr::TimeZoneLit {
                    value: z.clone(),
                    sloc,
                })
            }
            Some(Tok::DateTimeLit(dt)) => {
                self.advance();
                Ok(Expr::DateTimeLit {
                    value: dt.clone(),
                    sloc,
                })
            }
            Some(Tok::TimeTzLit(raw)) => {
                // `HH:MM:SS[.frac]±HH:MM` desugars to the record
                // `{ time = …, timeZone = … }`
                self.advance();
                let split = raw
                    .char_indices()
                    .skip(8) // past `HH:MM:SS`
                    .find(|(_, c)| *c == '+' || *c == '-')
                    .map(|(i, _)| i)
                    .ok_or_else(|| {
                        Error::Parse(sloc.clone(), "malformed time+timezone literal".to_string())
                    })?;
                let time = Rc::from(&raw[..split]);
                let tz = Rc::from(&raw[split..]);
                Ok(Expr::record(
                    alloc::vec![
                        (
                            Rc::from(TIME_FIELD),
                            Rc::new(Expr::TimeLit {
                                value: time,
                                sloc: sloc.clone()
                            })
                        ),
                        (
                            Rc::from(TIME_ZONE_FIELD),
                            Rc::new(Expr::TimeZoneLit {
                                value: tz,
                                sloc: sloc.clone()
                            })
                        ),
                    ],
                    sloc,
                ))
            }
            Some(Tok::StrLit(_)) | Some(Tok::StrLitMl(_)) | Some(Tok::InterpolationStart) => {
                // The lexer emits `StrLit(chunk), InterpStart, <expr>, InterpEnd,
                // StrLit(chunk), ...` — assemble into an InterpolatedText when
                // any interpolation is present, else a plain text literal.
                let mut parts: Vec<InterpolationPart> = Vec::new();
                let mut multiline = false;
                match &current {
                    Some(Tok::StrLit(s)) => {
                        self.advance();
                        parts.push(InterpolationPart::Text(s.clone()));
                    }
                    Some(Tok::StrLitMl(s)) => {
                        self.advance();
                        multiline = true;
                        parts.push(InterpolationPart::Text(s.clone()));
                    }
                    _ => {}
                }
                if matches!(self.current(), Some(Tok::InterpolationStart)) {
                    while matches!(self.current(), Some(Tok::InterpolationStart)) {
                        self.expect(Tok::InterpolationStart)?;
                        let inner = self.do_parse_expr()?;
                        self.expect(Tok::InterpolationEnd)?;
                        parts.push(InterpolationPart::Expr(Rc::new(inner)));
                        match self.current_cloned() {
                            Some(Tok::StrLit(s)) => {
                                self.advance();
                                parts.push(InterpolationPart::Text(s));
                            }
                            Some(Tok::StrLitMl(s)) => {
                                self.advance();
                                parts.push(InterpolationPart::Text(s));
                            }
                            _ => {}
                        }
                    }
                    if multiline {
                        parts = strip_multiline_indent(parts);
                    }
                    Ok(Expr::InterpolatedText { parts, sloc })
                } else {
                    // Plain string: the single text chunk
                    match parts.pop() {
                        Some(InterpolationPart::Text(s)) => {
                            if multiline {
                                // no interpolations: concatenating the stripped
                                // parts yields the single resulting text
                                let stripped =
                                    strip_multiline_indent(vec![InterpolationPart::Text(s)]);
                                let mut out = String::new();
                                for p in stripped {
                                    match p {
                                        InterpolationPart::Text(t) => out.push_str(&t),
                                        InterpolationPart::Expr(_) => unreachable!(),
                                    }
                                }
                                Ok(Expr::text(Rc::from(out.as_str()), sloc))
                            } else {
                                Ok(Expr::text(s, sloc))
                            }
                        }
                        _ => unreachable!("plain string always has one text chunk"),
                    }
                }
            }
            Some(Tok::True) => {
                self.advance();
                Ok(Expr::bool(true, sloc))
            }
            Some(Tok::False) => {
                self.advance();
                Ok(Expr::bool(false, sloc))
            }
            Some(Tok::Id(name)) => {
                self.advance();
                // `x@n` selects the n-th enclosing binder named `x`
                // (name-based de Bruijn); a bare `x` is `x@0`.
                let index = if self.consume(Tok::At) {
                    match self.current_cloned() {
                        Some(Tok::NaturalLit(n)) => {
                            self.advance();
                            usize::try_from(n).unwrap_or(usize::MAX)
                        }
                        _ => {
                            return Err(Error::Parse(
                                self.sloc(),
                                "expected a natural number after `@`".to_string(),
                            ))
                        }
                    }
                } else {
                    0
                };
                Ok(Expr::Var {
                    var: self.make_var_indexed(name.clone(), index),
                    sloc,
                })
            }
            Some(Tok::Some) => {
                self.advance();
                // import-expression argument: `Some x.y` is `Some (x.y)`
                let value = self.parse_expr_completion()?;
                Ok(Expr::OptionalSome {
                    value: Rc::new(value),
                    sloc,
                })
            }
            Some(Tok::None) => {
                self.advance();
                // `None T` carries its type argument; bare `None` is kept as a
                // builtin constant so the checker can type it as
                // `forall (a : Type) -> Optional a` (e.g. in `None : Optional T`)
                if self.is_expr_primary() {
                    let ty = self.parse_expr_completion()?;
                    Ok(Expr::OptionalNone {
                        elem_type: Rc::new(ty),
                        sloc,
                    })
                } else {
                    Ok(Expr::Builtin {
                        name: Rc::from(BUILTIN_NONE),
                        sloc,
                    })
                }
            }
            Some(Tok::Merge) => {
                self.advance();
                // operands are import-expressions (field access binds tighter
                // than merge: `merge h cfg.a` is `merge h (cfg.a)`)
                let handlers = self.parse_expr_completion()?;
                let union = self.parse_expr_completion()?;
                let annot = if self.consume(Tok::Colon) {
                    Some(Rc::new(self.do_parse_expr()?))
                } else {
                    None
                };
                Ok(Expr::Merge {
                    handlers: Rc::new(handlers),
                    union: Rc::new(union),
                    annot,
                    sloc,
                })
            }
            Some(Tok::ToMap) => {
                self.advance();
                let record = self.parse_expr_completion()?;
                let annot = if self.consume(Tok::Colon) {
                    Some(Rc::new(self.do_parse_expr()?))
                } else {
                    None
                };
                Ok(Expr::ToMap {
                    record: Rc::new(record),
                    annot,
                    sloc,
                })
            }
            Some(Tok::LParen) => {
                self.advance();
                // Inside parentheses `>` is unambiguous again
                let outer_no_gt = core::mem::replace(&mut self.no_gt, false);
                let expr = self.do_parse_expr()?;
                self.no_gt = outer_no_gt;
                self.expect(Tok::RParen)?;
                Ok(expr)
            }
            Some(Tok::Lambda) | Some(Tok::Backslash) => {
                self.advance();
                self.parse_lambda_common(sloc)
            }
            Some(Tok::LBracket) => {
                self.advance();
                self.parse_list(sloc)
            }
            Some(Tok::LBrace) => {
                self.advance();
                self.parse_record_or_type(sloc)
            }
            Some(Tok::Less) => {
                self.advance();
                self.parse_union(sloc)
            }
            Some(Tok::ImportPath(p)) => {
                self.advance();
                // TODO: the lexer already knows the scheme; give remote paths
                // their own token so this prefix sniffing can go away.
                let kind = if p.starts_with(HTTP_SCHEME) || p.starts_with(HTTPS_SCHEME) {
                    ImportKind::Remote(p.clone())
                } else {
                    ImportKind::Local(p.clone())
                };
                self.parse_import(kind, sloc)
            }
            Some(Tok::EnvImport(v)) => {
                self.advance();
                self.parse_import(ImportKind::Env(v.clone()), sloc)
            }
            Some(Tok::Missing) => {
                self.advance();
                self.parse_import(ImportKind::Missing, sloc)
            }

            _ => Err(self.take_lex_error().unwrap_or_else(|| {
                Error::Parse(
                    sloc,
                    match current {
                        Some(tok) => format!("Unexpected token: {:?}", tok),
                        None => "Unexpected end of input".to_string(),
                    },
                )
            })),
        }
    }

    /// Shared lambda body: `x`, `(x)`, `x : T` or `(x : T)`, then `-> e`.
    ///
    /// Inside parens the annotation is parsed as a full expression (arrows
    /// allowed); without parens it stops below arrow precedence so the
    /// lambda's own `->` is not swallowed by `A -> B` type sugar.
    fn parse_lambda_common(&mut self, sloc: SLoc) -> Result<Expr, Error> {
        let has_paren = self.consume(Tok::LParen);
        let (param_sloc, param) = self.expect_id_at("lambda parameter")?;

        let declared_type = if self.consume(Tok::Colon) {
            let ty = if has_paren {
                self.do_parse_expr()?
            } else {
                self.parse_expr_operator()?
            };
            Some(Rc::new(ty))
        } else {
            None
        };

        if has_paren {
            self.expect(Tok::RParen)?;
        }

        self.expect(Tok::Arrow)?;
        let binder = VarDef::with_type(param, param_sloc, declared_type);
        self.push_binder(binder.clone());
        let body = Rc::new(self.do_parse_expr()?);
        self.pop_binder();
        Ok(Expr::lambda(binder, body, sloc))
    }

    /// Parse a let expression: `let x : T = v in e` or `let x = v in e`
    fn parse_let(&mut self) -> Result<Expr, Error> {
        let sloc = self.sloc();
        self.expect(Tok::Let)?;

        let (binder_sloc, name) = self.expect_id_at("let binding name")?;

        // Optional type annotation comes before `=`
        let declared_type = if self.consume(Tok::Colon) {
            Some(Rc::new(self.do_parse_expr()?))
        } else {
            None
        };

        self.expect(Tok::Assign)?;
        // The value is parsed before the binder is pushed, so it cannot see
        // the variable it defines.
        let value = Rc::new(self.do_parse_expr()?);
        let binder = VarDef::with_value(name, binder_sloc, declared_type, value.clone());

        self.push_binder(binder.clone());
        // Chained lets: `let x = v let y = w in e` nests as
        // `let x = v in (let y = w in e)`
        let body = if self.current() == Some(&Tok::Let) {
            self.parse_let()?
        } else {
            self.expect(Tok::In)?;
            self.do_parse_expr()?
        };
        self.pop_binder();

        Ok(Expr::let_binding(binder, value, body, sloc))
    }

    /// Parse an assert expression: `assert : e : t` or `assert : a ≡ b`
    fn parse_assert(&mut self) -> Result<Expr, Error> {
        let sloc = self.sloc();
        self.expect(Tok::Assert)?;
        self.expect(Tok::Colon)?;
        let expr = self.do_parse_expr()?;
        match expr {
            Expr::Annot {
                expr: inner,
                type_annotation,
                ..
            } => Ok(Expr::Assert {
                expr: inner,
                type_annotation,
                sloc,
            }),
            Expr::TypeEquiv { left, right, .. } => Ok(Expr::AssertEquiv { left, right, sloc }),
            // `assert : T` asserts `T ≡ T`
            other => Ok(Expr::AssertEquiv {
                left: Rc::new(other.clone().with_sloc(sloc.clone())),
                right: Rc::new(other.with_sloc(sloc.clone())),
                sloc,
            }),
        }
    }

    /// Expect an identifier token
    fn expect_id(&mut self, context: &str) -> Result<Rc<str>, Error> {
        self.expect_id_at(context).map(|(_, name)| name)
    }

    /// Expect a record/union label. Unlike binders, labels may be `None` and
    /// `Some` (e.g. `merge { None = ..., Some = ... }`).
    fn expect_label(&mut self, context: &str) -> Result<Rc<str>, Error> {
        match &self.current {
            Some((_, Tok::None)) => {
                self.advance();
                Ok(Rc::from(BUILTIN_NONE))
            }
            Some((_, Tok::Some)) => {
                self.advance();
                Ok(Rc::from("Some"))
            }
            _ => self.expect_id(context),
        }
    }

    /// Expect an identifier token, returning its location and name
    fn expect_id_at(&mut self, context: &str) -> Result<(SLoc, Rc<str>), Error> {
        match &self.current {
            Some((sloc, Tok::Id(name))) => {
                let res = (sloc.clone(), name.clone());
                self.advance();
                Ok(res)
            }
            Some((_, t)) => Err(Error::Parse(
                self.sloc(),
                format!("Expected identifier in {}, found {:?}", context, t),
            )),
            None => Err(self.take_lex_error().unwrap_or_else(|| {
                Error::Parse(
                    self.eof_sloc.clone(),
                    format!("Expected identifier in {}, found EOF", context),
                )
            })),
        }
    }

    /// Parse an if expression: `if c then t else e`
    fn parse_if(&mut self) -> Result<Expr, Error> {
        let sloc = self.sloc();
        self.expect(Tok::If)?;
        let condition = self.do_parse_expr()?;
        self.expect(Tok::Then)?;
        let then_branch = self.do_parse_expr()?;
        self.expect(Tok::Else)?;
        let else_branch = self.do_parse_expr()?;
        Ok(Expr::if_then_else(
            condition,
            then_branch,
            else_branch,
            sloc,
        ))
    }

    /// Parse a forall expression: `forall x : T -> U`
    fn parse_forall(&mut self) -> Result<Expr, Error> {
        let sloc = self.sloc();
        self.expect(Tok::Forall)?;

        // Parse opening paren if present
        let has_paren = self.consume(Tok::LParen);

        let (param_sloc, param) = self.expect_id_at("forall parameter")?;
        let declared_type = if self.consume(Tok::Colon) {
            // Inside parens arrows are unambiguous; without parens stop
            // below arrow precedence so the forall's own `->` survives
            let ty = if has_paren {
                self.do_parse_expr()?
            } else {
                self.parse_expr_operator()?
            };
            Some(Rc::new(ty))
        } else {
            None
        };

        // Parse closing paren if we had opening
        if has_paren {
            self.expect(Tok::RParen)?;
        }

        self.expect(Tok::Arrow)?;

        let binder = VarDef::with_type(param, param_sloc, declared_type);
        self.push_binder(binder.clone());
        let body = self.do_parse_expr()?;
        self.pop_binder();
        Ok(Expr::forall(binder, body, sloc))
    }

    /// Parse a list: `[1, 2, 3]` or `[] : List T`
    fn parse_list(&mut self, sloc: SLoc) -> Result<Expr, Error> {
        if self.consume(Tok::RBracket) {
            // Empty list - check for type annotation
            if self.consume(Tok::Colon) {
                let ty = self.do_parse_expr()?;
                Ok(Expr::EmptyList {
                    annot: Rc::new(ty),
                    sloc: sloc.clone(),
                })
            } else {
                // HACK: bare `[]` is not dhall (the standard requires
                // `[] : List T`). It is kept as an `EmptyList` annotated with
                // the fabricated `Type`, which is ill-typed, so the type
                // checker rejects it instead of the parser.
                let type_node = Expr::TypeType { sloc: sloc.clone() };
                Ok(Expr::EmptyList {
                    annot: Rc::new(type_node),
                    sloc,
                })
            }
        } else {
            let mut elements = Vec::new();
            self.consume(Tok::Comma); // leading comma: `[ , x, y ]`
            loop {
                if matches!(self.current(), Some(Tok::RBracket)) {
                    break; // trailing comma: `[ x, y, ]`
                }
                elements.push(self.do_parse_expr()?);
                if !self.consume(Tok::Comma) {
                    break;
                }
            }
            self.expect(Tok::RBracket)?;
            Ok(Expr::ListLiteral {
                elems: elements.into_iter().map(Rc::new).collect(),
                sloc,
            })
        }
    }

    /// Parse a record: `{ x = v, ... }` (literal), `{ x : T, ... }` (type),
    /// `{=}` (empty literal) or `{}` (empty type).
    ///
    /// The distinction is purely syntactic: `=` after a field name means a
    /// literal field, `:` means a type field. Mixing them is an error.
    fn parse_record_or_type(&mut self, sloc: SLoc) -> Result<Expr, Error> {
        self.consume(Tok::Comma); // leading comma: `{ , x = 1 }` / `{ , = }`

        // `{=}` - empty record literal (optionally with commas: `{=,}` / `{ , =, }`)
        if self.consume(Tok::Assign) {
            self.consume(Tok::Comma);
            self.expect(Tok::RBrace)?;
            return Ok(Expr::EmptyRecord { sloc });
        }

        // `{}` - empty record type
        if self.consume(Tok::RBrace) {
            return Ok(Expr::RecordType {
                fields: Vec::new(),
                sloc,
            });
        }

        let mut fields: Vec<(Rc<str>, Rc<Expr>)> = Vec::new();
        let mut is_type = None; // Some(true) for record type, Some(false) for literal

        loop {
            if matches!(self.current(), Some(Tok::RBrace)) {
                break; // trailing comma: `{ x = 1, }`
            }
            // Dotted field path: `{ x.y.z = v }` desugars to nested records
            let mut path = vec![self.expect_label("record field name")?];
            while self.consume(Tok::Dot) {
                path.push(self.expect_label("dotted record field")?);
            }

            if self.consume(Tok::Colon) {
                // Type field
                match is_type {
                    Some(false) => {
                        return Err(Error::Parse(
                            sloc.clone(),
                            "cannot mix `=` (literal) and `:` (type) fields in a record"
                                .to_string(),
                        ))
                    }
                    _ => is_type = Some(true),
                }
                let ty = self.do_parse_expr()?;
                let wrapped = nest_dotted(&path[1..], ty, &sloc, true);
                fields.push((path[0].clone(), Rc::new(wrapped)));
            } else if self.consume(Tok::Assign) {
                match is_type {
                    Some(true) => {
                        return Err(Error::Parse(
                            sloc.clone(),
                            "cannot mix `=` (literal) and `:` (type) fields in a record"
                                .to_string(),
                        ))
                    }
                    _ => is_type = Some(false),
                }
                let value = self.do_parse_expr()?;
                let wrapped = nest_dotted(&path[1..], value, &sloc, false);
                fields.push((path[0].clone(), Rc::new(wrapped)));
            } else {
                // Punned field: `{ x }` is sugar for `{ x = x }` (literals only)
                if path.len() > 1 {
                    return Err(Error::Parse(
                        sloc.clone(),
                        "dotted punned field `{ x.y }` is not allowed".to_string(),
                    ));
                }
                match is_type {
                    Some(true) => {
                        return Err(Error::Parse(
                            sloc.clone(),
                            "cannot mix punned and `:` (type) fields in a record".to_string(),
                        ))
                    }
                    _ => is_type = Some(false),
                }
                let var = self.make_var(path[0].clone());
                fields.push((
                    path[0].clone(),
                    Rc::new(Expr::Var {
                        var,
                        sloc: sloc.clone(),
                    }),
                ));
            }

            if !self.consume(Tok::Comma) {
                break;
            }
        }

        self.expect(Tok::RBrace)?;

        match is_type {
            Some(true) => Ok(Expr::RecordType { fields, sloc }),
            _ => Ok(Expr::Record { fields, sloc }),
        }
    }

    /// Parse a union type or union constructor:
    /// `<Con1 : T1 | Con2 | ...>`, optionally with leading/trailing `|`
    /// delimiters, bare alternatives (no `: T`), and empty `< >`.
    /// `<...>.Con` parses as field selection on the union type (the
    /// dhall-standard encoding); the payload is supplied by ordinary
    /// application of the constructor.
    fn parse_union(&mut self, sloc: SLoc) -> Result<Expr, Error> {
        let mut variants: Vec<(Rc<str>, Option<Rc<Expr>>)> = Vec::new();
        // `< A = v >` — a union LITERAL: exactly one alternative carries a
        // value with `=`
        let mut literal: Option<(Rc<str>, Rc<Expr>)> = None;

        self.consume(Tok::VBar); // leading delimiter

        // An alternative type is a full `expression`; `no_gt` keeps the
        // closing `>` from being read as an ordering comparison.
        let outer_no_gt = core::mem::replace(&mut self.no_gt, true);
        while !matches!(self.current(), Some(Tok::Greater)) {
            let name = self.expect_label("union alternative name")?;
            if self.consume(Tok::Assign) {
                let value = Rc::new(self.do_parse_expr()?);
                // HACK: a second `=` alternative silently replaces the first,
                // so `< A = 1 | B = 2 >` drops `A`. Bare `=` alternatives are
                // not dhall at all; they are a dhallx convenience.
                literal = Some((name.clone(), value));
                variants.push((name, None));
            } else if self.consume(Tok::Colon) {
                variants.push((name, Some(Rc::new(self.do_parse_expr()?))));
            } else {
                variants.push((name, None)); // bare alternative
            }
            if !self.consume(Tok::VBar) {
                break;
            }
        }
        self.no_gt = outer_no_gt;
        self.expect(Tok::Greater)?;

        if let Some((constructor, value)) = literal {
            return Ok(Expr::UnionLiteral {
                constructor,
                value: Some(value),
                union_type: Rc::new(
                    Expr::UnionType {
                        alts: variants,
                        sloc: SLoc::unknown(),
                    }
                    .with_sloc(sloc.clone()),
                ),
                sloc,
            });
        }

        let union_type = Expr::UnionType {
            alts: variants,
            sloc: sloc.clone(),
        };

        // `<...>.Con` — field access on the union type yields the constructor
        if self.consume(Tok::Dot) {
            let constructor = self.expect_label("union constructor")?;
            Ok(Expr::FieldAccess {
                record: Rc::new(union_type),
                field: constructor,
                sloc,
            })
        } else {
            Ok(union_type)
        }
    }
}

/// Render `name = value` in dotted form (`name.a.b = v`) when `value` is a
/// nested single-field record chain.
fn dotted_field(name: &Rc<str>, value: &Expr) -> String {
    let mut prefix = (*name).to_string();
    let mut cur = value;
    loop {
        match &cur {
            Expr::Record { fields, .. } if fields.len() == 1 => {
                let (k, v) = &fields[0];
                prefix.push('.');
                prefix.push_str(k);
                cur = v;
            }
            _ => {
                return format!("{} = {}", prefix, cur);
            }
        }
    }
}

/// Wrap `value` in nested single-field records for a dotted path tail:
/// `nest_dotted([y, z], v)` = `{ y = { z = v } }` (or record types when
/// `is_type`). An empty path returns `value` unchanged.
fn nest_dotted(path: &[Rc<str>], value: Expr, sloc: &SLoc, is_type: bool) -> Expr {
    let mut node = value;
    for label in path.iter().rev() {
        let fields = vec![(label.clone(), Rc::new(node))];
        node = if is_type {
            Expr::RecordType {
                fields,
                sloc: sloc.clone(),
            }
        } else {
            Expr::record(fields, sloc.clone())
        };
    }
    node
}

impl Parser {
    /// Parse a Dhall expression from a token stream (for testing)
    pub fn parse_expr_from_tokens(tokens: Vec<(SLoc, Tok)>) -> Result<Expr, Error> {
        let mut parser = Parser::from_tokens(tokens);
        parser.do_parse_file()
    }

    /// Parse a Dhall expression from a source string
    pub fn parse_source(source: &str) -> Result<Expr, Error> {
        Self::parse_with_label("<source>", source)
    }

    /// Parse a Dhall expression from a string, reporting errors against `label`
    /// (a file path under std, any label in nostd)
    pub fn parse_with_label(label: &str, source: &str) -> Result<Expr, Error> {
        let buf = source.as_bytes().to_vec();
        let lexer = Lexer::new(label, buf);
        let mut parser = Parser::from_lexer(lexer);
        parser.do_parse_file()
    }

    /// Parse a Dhall expression from a source string, using `ctx`'s builtins
    /// for slashed-identifier lexing (custom builtins with `/` in their name)
    pub fn parse_source_with_ctx(source: &str, ctx: &crate::Context) -> Result<Expr, Error> {
        Self::parse_with_label_ctx("<source>", source, ctx)
    }

    /// Like [`Parser::parse_with_label`], but lexes with the builtin modules
    /// of `ctx` instead of just the standard ones
    pub fn parse_with_label_ctx(
        label: &str,
        source: &str,
        ctx: &crate::Context,
    ) -> Result<Expr, Error> {
        let buf = source.as_bytes().to_vec();
        let lexer = Lexer::new(label, buf).with_context(ctx);
        let mut parser = Parser::from_lexer(lexer);
        parser.do_parse_file()
    }

    /// Parse a Dhall expression from a token stream (convenience method)
    pub fn parse_expr(tokens: Vec<(SLoc, Tok)>) -> Result<Expr, Error> {
        Parser::parse_expr_from_tokens(tokens)
    }

    /// Like [`Parser::parse_with_label_ctx`], but also returns the comments
    /// the lexer skipped (for `dhall --format`, which re-emits them).
    pub fn parse_with_label_ctx_trivia(
        label: &str,
        source: &str,
        ctx: &crate::Context,
    ) -> Result<(Expr, Vec<crate::lex::Comment>), Error> {
        let buf = source.as_bytes().to_vec();
        let lexer = Lexer::new(label, buf).with_context(ctx);
        let mut parser = Parser::from_lexer(lexer);
        let expr = parser.do_parse_file()?;
        Ok((expr, parser.lexer.comments()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_type_interning() {
        let ctx = crate::Context::new();
        let sloc = SLoc::unknown();
        let ty1 = ctx.intern_type(Rc::new(Expr::NaturalType { sloc: sloc.clone() }));
        let ty2 = ctx.intern_type(Rc::new(Expr::NaturalType { sloc }));

        // Same type should return same Rc
        assert!(Rc::ptr_eq(&ty1, &ty2));
    }

    #[test]
    fn test_node_creation() {
        let sloc = SLoc::unknown();
        let node = Expr::natural(42, sloc.clone());

        assert!(matches!(node, Expr::Natural { value: 42, .. }));
        assert_eq!(node.sloc().file, sloc.file);
    }

    #[test]
    fn test_lambda_node() {
        let sloc = SLoc::unknown();
        let binder = VarDef::new(Rc::from("x"), sloc.clone());
        let body = Rc::new(Expr::var(Rc::from("x"), sloc.clone()));
        let lambda = Expr::lambda(binder.clone(), body.clone(), sloc.clone());

        match &lambda {
            Expr::Lambda { binder: b, .. } => assert_eq!(b.name.as_ref(), "x"),
            _ => panic!("Expected Lambda"),
        }

        // Body should be shared (Rc)
        let lambda2 = Expr::lambda(binder, body.clone(), sloc);
        assert!(Rc::ptr_eq(lambda.body(), lambda2.body()));
    }

    // Helper for pattern matching in tests
    impl Expr {
        fn body(&self) -> &Rc<Expr> {
            match self {
                Expr::Lambda { body, .. } => body,
                _ => panic!("Not a lambda"),
            }
        }
    }

    /// Parse a whole input. Uses `do_parse_file`, so the trailing-token and
    /// lexer-error checks are exercised by every test below.
    fn lex_and_parse(source: &str) -> Result<Expr, Error> {
        Parser::parse_source(source)
    }

    /// Assert that `source` is a fixed point of the printer and that printing
    /// it and re-parsing reproduces the same tree.
    fn roundtrip(source: &str) {
        let expr = lex_and_parse(source)
            .unwrap_or_else(|e| panic!("{:?} does not parse: {:?}", source, e));
        let printed = format!("{}", expr);
        assert_eq!(printed, source, "not in canonical printed form");
        let reparsed = lex_and_parse(&printed)
            .unwrap_or_else(|e| panic!("{:?} does not re-parse: {:?}", printed, e));
        assert_eq!(reparsed, expr, "round-trip changed the tree");
    }

    /// Canonical printed forms. `VarDef`'s equality includes the binder's
    /// source location, so the table holds printed spellings rather than
    /// arbitrary ones: `\(x : T) -> e` prints as `\x : T -> e` and the two
    /// spellings put the binder at different columns.
    const CANONICAL: &[&str] = &[
        "1",
        "-5",
        "3.14",
        "True",
        "\"hello\"",
        "0x\"00ff\"",
        "x",
        "x@1",
        "Natural/fold",
        "Natural",
        "Type",
        "Kind",
        "Sort",
        "\\x : Natural -> x",
        "forall (x : Natural) -> Natural",
        "Natural -> Natural -> Natural",
        "f x",
        "f (g x)",
        "f x y",
        "f (x y) z",
        "f.x",
        "f.x.y",
        "(f x).y",
        "f.{ x, y }",
        "f.({ x : Natural })",
        "let x = 1 in x",
        "let x : Natural = 1 in x",
        "let x = (1 : Natural) in x",
        "let x = 1 in let y = 2 in x + y",
        "if True then 1 else 2",
        "(x : Natural)",
        "((x : Natural) : Type)",
        "(1 + 1 : Natural)",
        "assert : 1 + 1 : Natural",
        "assert : 1 + 1 ≡ 2",
        "a ∧ b",
        "a // b",
        "a ⩓ b",
        "a ≡ b",
        "a || b",
        "a && b",
        "a ++ b",
        "a # b",
        "a + b",
        "a - b",
        "a * b",
        "a / b",
        "a % b",
        "a == b",
        "a != b",
        "a <= b",
        "a > b",
        "a >= b",
        "1 < 2",
        "a < b + 1",
        "a <b>",
        "a || b && c",
        "a // b ⩓ c",
        "a ++ b # c",
        "a + b * c",
        "(1 + 2) * 3",
        "1 + 2 * 3",
        "a - (b - c)",
        "a - b - c",
        "!(a && b)",
        "!a",
        "!a == b",
        "merge (f x) y",
        "merge h u : Natural",
        "toMap r",
        "toMap r : List Natural",
        "{ x = 1, y = 2 }",
        "{ x.y = 1, z = 2 }",
        "{=}",
        "{}",
        "{ x : Natural }",
        "[1, 2, 3]",
        "[] : List Natural",
        "[] : List (List Natural)",
        "Some 1",
        "Some (f x)",
        "Some (None Natural)",
        "None Natural",
        "None (List Natural)",
        "Optional Natural",
        "List Natural",
        "List (List Natural)",
        "<A : Natural | B>",
        "<A : Natural -> Natural>",
        "<A : (Natural > Natural)>",
        "<A : Natural>.A",
        "<A : Natural>.A 1",
        "r with x = 1",
        "r with a.b = 1",
        "(a // b) with x = 1",
        "r with a.b = 1 with c = 2",
        "a ? b",
        "\"a${x}b\"",
        "f (merge h u)",
        "(\\x : Natural -> x) 1",
        "forall (a : Type) -> a -> a",
    ];

    #[test]
    fn display_roundtrips() {
        for source in CANONICAL {
            roundtrip(source);
        }
    }

    /// The round-trip failures the review found, pinned directly: each of
    /// these used to print as a different term.
    #[test]
    fn display_parenthesizes_operands() {
        for (source, expected) in [
            ("(1 + 2) * 3", "(1 + 2) * 3"),
            ("f (g x)", "f (g x)"),
            ("!(a && b)", "!(a && b)"),
            ("merge (f x) y", "merge (f x) y"),
            ("(a // b) with x = 1", "(a // b) with x = 1"),
            ("[1] # [2]", "[1] # [2]"),
            ("[] : List Natural", "[] : List Natural"),
            ("let x : Natural = 1 in x", "let x : Natural = 1 in x"),
        ] {
            assert_eq!(format!("{}", lex_and_parse(source).unwrap()), expected);
        }
    }

    /// The operator chain, loosest first: `≡`, `?`, `||`, `+`, `++`, `#`,
    /// `&&`, `∧`, `⫽`, `⩓`, `*`, `==`, `!=`.
    #[test]
    fn operator_precedence() {
        assert!(matches!(
            lex_and_parse("a || b && c").unwrap(),
            Expr::Or { right, .. } if matches!(&*right, Expr::And { .. })
        ));
        assert!(matches!(
            lex_and_parse("a ⫽ b ⩓ c").unwrap(),
            Expr::Prefer { right, .. } if matches!(&*right, Expr::CombineTypes { .. })
        ));
        assert!(matches!(
            lex_and_parse("a ++ b # c").unwrap(),
            Expr::TextConcat { right, .. } if matches!(&*right, Expr::ListAppend { .. })
        ));
        assert!(matches!(
            lex_and_parse("a + b * c").unwrap(),
            Expr::Add { right, .. } if matches!(&*right, Expr::Multiply { .. })
        ));
        assert!(matches!(
            lex_and_parse("a ∧ b ⫽ c").unwrap(),
            Expr::Combine { right, .. } if matches!(&*right, Expr::Prefer { .. })
        ));
        assert!(matches!(
            lex_and_parse("a ≡ b ∧ c").unwrap(),
            Expr::TypeEquiv { right, .. } if matches!(&*right, Expr::Combine { .. })
        ));
    }

    /// `True || False && False` is `True || (False && False)`, i.e. `True`.
    /// Sharing one precedence level for `||` and `&&` made it `False`.
    #[test]
    fn or_is_looser_than_and() {
        let ctx = crate::Context::new();
        let expr = Rc::new(lex_and_parse("True || False && False").unwrap());
        assert_eq!(format!("{}", crate::eval::normalize(&ctx, &expr)), "True");
    }

    /// `<` is both the union-type opener and the ordering comparison. A union
    /// needs a label followed by `:`, `|`, `>` or `=`, so `1 < 2` is a
    /// comparison while `a < b >` stays the application of `a` to `<b>`.
    #[test]
    fn less_is_union_or_comparison() {
        assert!(matches!(lex_and_parse("1 < 2").unwrap(), Expr::Less { .. }));
        assert!(matches!(
            lex_and_parse("a < b + 1").unwrap(),
            Expr::Less { right, .. } if matches!(&*right, Expr::Add { .. })
        ));
        assert!(matches!(
            lex_and_parse("< A : Natural >").unwrap(),
            Expr::UnionType { .. }
        ));
        assert!(matches!(
            lex_and_parse("< >").unwrap(),
            Expr::UnionType { ref alts, .. } if alts.is_empty()
        ));
        // `a < b >` is `a (<b>)`, as in the reference grammar
        assert!(matches!(
            lex_and_parse("a < b >").unwrap(),
            Expr::App { arg, .. } if matches!(&*arg, Expr::UnionType { .. })
        ));
        // and inside a union alternative the closing `>` still wins
        assert!(matches!(
            lex_and_parse("< A : 1 < 2 >").unwrap(),
            Expr::UnionType { .. }
        ));
    }

    #[test]
    fn parse_errors() {
        for source in [
            // trailing tokens
            "Natural )",
            "1 2 )",
            "a // b with x = 1",
            "x : Natural :",
            // unterminated strings
            "1 \"unterminated",
            "\"abc",
            // mixed record fields
            "{ x = 1, y : Natural }",
            "{ x : Natural, y = 1 }",
            "{ x, y : Natural }",
        ] {
            assert!(
                lex_and_parse(source).is_err(),
                "{:?} should not parse",
                source
            );
        }
    }

    /// `do_parse_expr` stops at the first complete expression; only
    /// `do_parse_file` rejects what follows it.
    #[test]
    fn whole_input_must_be_consumed() {
        let mut parser = Parser::from_lexer(Lexer::new("test.dhall", b"Natural )".to_vec()));
        assert!(parser.do_parse_expr().is_ok());
        assert!(Parser::parse_source("Natural )").is_err());
    }

    /// A lexer error leaves `current` at `None`, so the trailing-token check
    /// cannot see it: `do_parse_file` has to surface it explicitly.
    #[test]
    fn lex_error_after_expression_is_reported() {
        let err = Parser::parse_source("1 \"unterminated").unwrap_err();
        assert!(matches!(err, Error::Lex(_, _)), "{:?}", err);
    }

    #[test]
    fn test_parse_natural() {
        let node = lex_and_parse("42").unwrap();
        assert!(matches!(node, Expr::Natural { value: 42, .. }));
        assert_eq!(format!("{}", node), "42");
    }

    #[test]
    fn test_parse_negative_integer() {
        let node = lex_and_parse("-5").unwrap();
        assert!(matches!(node, Expr::Integer { value: -5, .. }));
        assert_eq!(format!("{}", node), "-5");
    }

    #[test]
    fn test_parse_double() {
        let node = lex_and_parse("3.14").unwrap();
        let expected: f64 = "3.14".parse().unwrap();
        assert!(matches!(node, Expr::Double { value: n, .. } if (n - expected).abs() < 0.001));
        assert_eq!(format!("{}", node), "3.14");
    }

    #[test]
    fn test_parse_bool() {
        let node = lex_and_parse("True").unwrap();
        assert!(matches!(node, Expr::Bool { value: true, .. }));
        assert_eq!(format!("{}", node), "True");

        let node = lex_and_parse("False").unwrap();
        assert!(matches!(node, Expr::Bool { value: false, .. }));
        assert_eq!(format!("{}", node), "False");
    }

    #[test]
    fn test_parse_string() {
        let node = lex_and_parse("\"hello\"").unwrap();
        match &node {
            Expr::Text { value: s, .. } => assert_eq!(s.as_ref(), "hello"),
            _ => panic!("Expected Text"),
        }
        assert_eq!(format!("{}", node), "\"hello\"");
    }

    #[test]
    fn test_parse_variable() {
        let node = lex_and_parse("x").unwrap();
        match &node {
            Expr::Var { var, .. } => {
                assert_eq!(var.name.as_ref(), "x");
                // Free variable: no def link
                assert!(var.def.is_none());
                assert_eq!(var.index, 0);
            }
            _ => panic!("Expected Var"),
        }
        assert_eq!(format!("{}", node), "x");
    }

    #[test]
    fn test_parse_application() {
        let node = lex_and_parse("f x").unwrap();
        match &node {
            Expr::App { func, arg, .. } => {
                match &**func {
                    Expr::Var { var: f, .. } => assert_eq!(f.name.as_ref(), "f"),
                    _ => panic!("Expected Var"),
                }
                match &**arg {
                    Expr::Var { var: x, .. } => assert_eq!(x.name.as_ref(), "x"),
                    _ => panic!("Expected Var"),
                }
            }
            _ => panic!("Expected App"),
        }
        assert_eq!(format!("{}", node), "f x");
    }

    #[test]
    fn test_parse_lambda_simple() {
        let node = lex_and_parse("λx -> x").unwrap();
        match &node {
            Expr::Lambda { binder, .. } => {
                assert_eq!(binder.name.as_ref(), "x");
                assert!(binder.declared_type.is_none());
            }
            _ => panic!("Expected Lambda"),
        }
        assert_eq!(format!("{}", node), "\\x -> x");
    }

    #[test]
    fn test_parse_lambda_with_type() {
        let node = lex_and_parse("λx : Natural -> x").unwrap();
        match &node {
            Expr::Lambda { binder, .. } => {
                assert_eq!(binder.name.as_ref(), "x");
                assert!(binder.declared_type.is_some());
            }
            _ => panic!("Expected Lambda with type"),
        }
        assert_eq!(format!("{}", node), "\\x : Natural -> x");
    }

    #[test]
    fn test_parse_ascii_lambda_simple() {
        let node = lex_and_parse("\\x -> x").unwrap();
        match &node {
            Expr::Lambda { binder, .. } => {
                assert_eq!(binder.name.as_ref(), "x");
                assert!(binder.declared_type.is_none());
            }
            _ => panic!("Expected Lambda"),
        }
        assert_eq!(format!("{}", node), "\\x -> x");
    }

    #[test]
    fn test_parse_ascii_lambda_with_parens() {
        let node = lex_and_parse("\\(x) -> x").unwrap();
        match &node {
            Expr::Lambda { binder, .. } => {
                assert_eq!(binder.name.as_ref(), "x");
                assert!(binder.declared_type.is_none());
            }
            _ => panic!("Expected Lambda"),
        }
        assert_eq!(format!("{}", node), "\\x -> x");
    }

    #[test]
    fn test_parse_ascii_lambda_with_type() {
        let node = lex_and_parse("\\x : Natural -> x").unwrap();
        match &node {
            Expr::Lambda { binder, .. } => {
                assert_eq!(binder.name.as_ref(), "x");
                assert!(binder.declared_type.is_some());
            }
            _ => panic!("Expected Lambda with type"),
        }
        assert_eq!(format!("{}", node), "\\x : Natural -> x");
    }

    #[test]
    fn test_parse_union_type() {
        let node = lex_and_parse("<Left : Natural | Right : Text>").unwrap();
        match &node {
            Expr::UnionType { alts: variants, .. } => {
                assert_eq!(variants.len(), 2);
                assert_eq!(variants[0].0.as_ref(), "Left");
                assert_eq!(variants[1].0.as_ref(), "Right");
            }
            _ => panic!("Expected UnionType, got: {:?}", node),
        }
        assert_eq!(format!("{}", node), "<Left : Natural | Right : Text>");
    }

    #[test]
    fn test_parse_union_literal() {
        // `.Ctor` is field access on the union type; the payload is applied
        let node = lex_and_parse("<Left : Natural | Right : Text>.Left 42").unwrap();
        match &node {
            Expr::App { func, arg, .. } => {
                match &**func {
                    Expr::FieldAccess { record, field, .. } => {
                        assert_eq!(field.as_ref(), "Left");
                        assert!(matches!(&**record, Expr::UnionType { .. }));
                    }
                    _ => panic!("Expected FieldAccess, got: {:?}", func),
                }
                assert!(matches!(&**arg, Expr::Natural { value: 42, .. }));
            }
            _ => panic!("Expected App, got: {:?}", node),
        }
        assert_eq!(
            format!("{}", node),
            "<Left : Natural | Right : Text>.Left 42"
        );
    }

    #[test]
    fn test_parse_union_bare_and_delims() {
        // bare alternatives, leading/trailing delimiters, empty union
        let node = lex_and_parse("< | x | y : Natural | >").unwrap();
        match &node {
            Expr::UnionType { alts: variants, .. } => {
                assert_eq!(variants.len(), 2);
                assert!(variants[0].1.is_none(), "x should be bare");
                assert!(variants[1].1.is_some(), "y should have a payload");
            }
            _ => panic!("Expected UnionType, got: {:?}", node),
        }
        assert!(matches!(
            lex_and_parse("< >").unwrap(),
            Expr::UnionType { alts: ref v, .. } if v.is_empty()
        ));
        assert!(matches!(
            lex_and_parse("< | >").unwrap(),
            Expr::UnionType { alts: ref v, .. } if v.is_empty()
        ));
        // bare union literal: `< a >.a` is field access, no application
        let node = lex_and_parse("< a >.a").unwrap();
        assert!(matches!(
            node,
            Expr::FieldAccess { ref field, .. } if field.as_ref() == "a"
        ));
    }

    #[test]
    fn test_parse_interpolation() {
        let node = lex_and_parse("\"hello ${name}!\"").unwrap();
        match &node {
            Expr::InterpolatedText { parts, .. } => {
                assert_eq!(parts.len(), 3);
                assert!(matches!(&parts[0], InterpolationPart::Text(t) if t.as_ref() == "hello "));
                assert!(matches!(&parts[1], InterpolationPart::Expr(_)));
                assert!(matches!(&parts[2], InterpolationPart::Text(t) if t.as_ref() == "!"));
            }
            _ => panic!("Expected InterpolatedText, got: {:?}", node),
        }
        // plain string still parses as Text
        assert!(matches!(
            lex_and_parse("\"plain\"").unwrap(),
            Expr::Text { .. }
        ));
        // interpolation at the very start (no leading chunk)
        let node = lex_and_parse("\"${x}\"").unwrap();
        assert!(matches!(node, Expr::InterpolatedText { .. }));
    }

    #[test]
    fn test_parse_let() {
        let node = lex_and_parse("let x = 1 in x").unwrap();
        match &node {
            Expr::Let { binder, .. } => {
                assert_eq!(binder.name.as_ref(), "x");
            }
            _ => panic!("Expected Let"),
        }
        assert_eq!(format!("{}", node), "let x = 1 in x");
    }

    #[test]
    fn test_parse_if() {
        let node = lex_and_parse("if True then 1 else 2").unwrap();
        assert!(matches!(node, Expr::If { .. }));
        assert_eq!(format!("{}", node), "if True then 1 else 2");
    }

    #[test]
    fn test_parse_parentheses() {
        let node = lex_and_parse("(42)").unwrap();
        assert!(matches!(node, Expr::Natural { value: 42, .. }));
        assert_eq!(format!("{}", node), "42");
    }

    #[test]
    fn test_parse_arithmetic() {
        let node = lex_and_parse("1 + 2 * 3").unwrap();
        // Multiplication has higher precedence
        match &node {
            Expr::Add { left, right, .. } => {
                assert!(matches!(&**left, Expr::Natural { value: 1, .. }));
                assert!(matches!(&**right, Expr::Multiply { .. }));
            }
            _ => panic!("Expected Add"),
        }
        assert_eq!(format!("{}", node), "1 + 2 * 3");
    }

    #[test]
    fn test_parse_record() {
        let node = lex_and_parse("{ x = 1, y = 2 }").unwrap();
        match &node {
            Expr::Record { ref fields, .. } => assert_eq!(fields.len(), 2),
            _ => panic!("Expected Record"),
        }
        assert_eq!(format!("{}", node), "{ x = 1, y = 2 }");
    }

    #[test]
    fn test_parse_field_access() {
        let node = lex_and_parse("r.x").unwrap();
        match &node {
            Expr::FieldAccess { record, field, .. } => {
                match &**record {
                    Expr::Var { var, .. } => assert_eq!(var.name.as_ref(), "r"),
                    _ => panic!("Expected Var"),
                }
                assert_eq!(field.as_ref(), "x");
            }
            _ => panic!("Expected FieldAccess"),
        }
        assert_eq!(format!("{}", node), "r.x");
    }

    #[test]
    fn test_parse_list() {
        let node = lex_and_parse("[1, 2, 3]").unwrap();
        match &node {
            Expr::ListLiteral {
                elems: ref elements,
                ..
            } => assert_eq!(elements.len(), 3),
            _ => panic!("Expected ListLiteral"),
        }
        assert_eq!(format!("{}", node), "[1, 2, 3]");
    }

    #[test]
    fn test_parse_combine() {
        let node = lex_and_parse("a ∧ b").unwrap();
        match &node {
            Expr::Combine { .. } => {}
            _ => panic!("Expected Combine"),
        }
        assert_eq!(format!("{}", node), "a ∧ b");
    }

    #[test]
    fn test_parse_annot() {
        // x : Natural
        let node = lex_and_parse("x : Natural").unwrap();
        match &node {
            Expr::Annot { .. } => {}
            _ => panic!("Expected Annot"),
        }
        assert_eq!(format!("{}", node), "(x : Natural)");
    }

    #[test]
    fn test_parse_forall() {
        let node = lex_and_parse("∀(x : Natural) -> x").unwrap();
        match &node {
            Expr::Forall { .. } => {}
            _ => panic!("Expected Forall"),
        }
        assert_eq!(format!("{}", node), "forall (x : Natural) -> x");
    }

    #[test]
    fn test_parse_complex() {
        // Test a more complex expression
        let node = lex_and_parse("λx -> let y = x + 1 in y * 2").unwrap();
        match &node {
            Expr::Lambda { .. } => {}
            _ => panic!("Expected Lambda"),
        }
        assert_eq!(format!("{}", node), "\\x -> let y = x + 1 in y * 2");
    }

    #[test]
    fn test_var_def_linking() {
        let node = lex_and_parse("λ(x : Natural) -> x").unwrap();
        match &node {
            Expr::Lambda { binder, body, .. } => {
                match &**body {
                    Expr::Var { var, .. } => {
                        assert_eq!(var.name.as_ref(), "x");
                        assert_eq!(var.index, 0);
                        // The var links straight to its binder
                        let def = var.def.as_ref().unwrap();
                        assert!(Rc::ptr_eq(def, binder));
                    }
                    _ => panic!("Expected Var in lambda body"),
                }
            }
            _ => panic!("Expected Lambda"),
        }
    }

    #[test]
    fn test_var_shadowing_links_nearest_binder() {
        let node = lex_and_parse("λ(x : Natural) -> λ(x : Text) -> x").unwrap();
        match &node {
            Expr::Lambda {
                binder: outer,
                body,
                ..
            } => match &**body {
                Expr::Lambda {
                    binder: inner,
                    body,
                    ..
                } => match &**body {
                    Expr::Var { var, .. } => {
                        // Inner x refers to the inner binder, not the outer one
                        assert!(Rc::ptr_eq(var.def.as_ref().unwrap(), inner));
                        assert!(!Rc::ptr_eq(var.def.as_ref().unwrap(), outer));
                    }
                    _ => panic!("Expected Var"),
                },
                _ => panic!("Expected inner Lambda"),
            },
            _ => panic!("Expected outer Lambda"),
        }
    }

    #[test]
    fn test_let_var_links_to_value() {
        let node = lex_and_parse("let x = 1 in x").unwrap();
        match &node {
            Expr::Let { binder, value, .. } => {
                match &binder.value {
                    Some(v) => assert!(Rc::ptr_eq(v, value)),
                    None => panic!("Binder should share the let value"),
                }
                match &node {
                    Expr::Let { body, .. } => match &**body {
                        Expr::Var { var, .. } => {
                            assert!(Rc::ptr_eq(var.def.as_ref().unwrap(), binder));
                        }
                        _ => panic!("Expected Var in let body"),
                    },
                    _ => unreachable!(),
                }
            }
            _ => panic!("Expected Let"),
        }
    }

    #[test]
    fn test_parse_some() {
        let node = lex_and_parse("Some 1").unwrap();
        match &node {
            Expr::OptionalSome { value: v, .. } => match &**v {
                Expr::Natural { value: 1, .. } => {}
                _ => panic!("Expected Natural(1)"),
            },
            _ => panic!("Expected OptionalSome, got: {:?}", node),
        }
        assert_eq!(format!("{}", node), "Some 1");
    }

    #[test]
    fn test_parse_none() {
        // None applied to a type
        let node = lex_and_parse("None Natural").unwrap();
        assert!(matches!(&node, Expr::OptionalNone { .. }));

        // Bare None: kept as a builtin constant for the type checker
        let node = lex_and_parse("None").unwrap();
        match &node {
            Expr::Builtin { name, .. } => assert_eq!(name.as_ref(), "None"),
            _ => panic!("Expected Builtin(None), got: {:?}", node),
        }
    }

    #[test]
    fn test_parse_merge_keyword() {
        let node = lex_and_parse("merge { Left = f } x : Natural").unwrap();
        match &node {
            Expr::Merge {
                handlers: _,
                union: _,
                annot: Some(_),
                ..
            } => {}
            _ => panic!("Expected Merge with annotation, got: {:?}", node),
        }
        let node = lex_and_parse("merge { Left = f } x").unwrap();
        match &node {
            Expr::Merge { annot: None, .. } => {}
            _ => panic!("Expected Merge without annotation"),
        }
    }

    #[test]
    fn test_parse_assert() {
        let node = lex_and_parse("assert : 1 + 1 : Natural").unwrap();
        assert!(matches!(node, Expr::Assert { .. }));

        let node = lex_and_parse("assert : 1 + 1 ≡ 2").unwrap();
        assert!(matches!(node, Expr::AssertEquiv { .. }));
    }

    #[test]
    fn test_parse_tomap() {
        let node = lex_and_parse("toMap r").unwrap();
        match &node {
            Expr::ToMap { annot: None, .. } => {}
            _ => panic!("Expected ToMap, got: {:?}", node),
        }
        let node = lex_and_parse("toMap r : List Natural").unwrap();
        match &node {
            Expr::ToMap { annot: Some(_), .. } => {}
            _ => panic!("Expected ToMap with annotation"),
        }
    }

    #[test]
    fn test_parse_with() {
        let node = lex_and_parse("r with x = 1").unwrap();
        match &node {
            Expr::FieldModification { path, .. } => {
                assert_eq!(path.len(), 1);
                assert_eq!(path[0], PathComponent::Label(Rc::from("x")));
            }
            _ => panic!("Expected FieldModification, got: {:?}", node),
        }
        // dotted path and chained with stay left-associative
        let node = lex_and_parse("r with a.b = 1 with c = 2").unwrap();
        match &node {
            Expr::FieldModification { path, record, .. } => {
                assert_eq!(path.len(), 1);
                assert!(
                    matches!(&**record, Expr::FieldModification { path, .. } if path.len() == 2)
                );
            }
            _ => panic!("Expected chained FieldModification, got: {:?}", node),
        }
    }

    #[test]
    fn test_arrow_type_sugar() {
        // `Natural -> Natural` desugars to an anonymous forall
        let node = lex_and_parse("Natural -> Natural").unwrap();
        match &node {
            Expr::Forall { binder, body, .. } => {
                assert_eq!(binder.name.as_ref(), "_");
                assert!(binder.declared_type.is_some());
                assert!(matches!(&**body, Expr::Var { .. }));
            }
            _ => panic!("Expected Forall from arrow sugar, got: {:?}", node),
        }

        // Right-associative: Natural -> Natural -> Natural = Natural -> (Natural -> Natural)
        let node = lex_and_parse("Natural -> Natural -> Natural").unwrap();
        match &node {
            Expr::Forall { body, .. } => {
                assert!(matches!(&**body, Expr::Forall { .. }));
            }
            _ => panic!("Expected right-nested Forall"),
        }
    }

    #[test]
    fn test_forall_ascii_keyword() {
        let node = lex_and_parse("forall(x : Natural) -> x").unwrap();
        match &node {
            Expr::Forall { binder, .. } => {
                assert_eq!(binder.name.as_ref(), "x");
                assert!(binder.declared_type.is_some());
            }
            _ => panic!("Expected Forall, got: {:?}", node),
        }
    }
}
