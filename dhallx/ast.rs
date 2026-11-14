//! Dhall AST: nodes with source locations, the full expression enum, parser.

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

// Variables and binders

/// Binder definition, shared via `Rc` between the binding form and its `Var`
/// uses; the type checker caches the variable's type in `ty`.
#[derive(Debug)]
pub struct VarDef {
    pub name: Rc<str>,
    pub sloc: SLoc,
    /// Declared type: lambda/forall annotation, or a let's type annotation
    pub declared_type: Option<Rc<Node>>,
    /// Bound value (let bindings); `None` for lambda/forall binders
    pub value: Option<Rc<Node>>,
    /// Type checker cache: the type of the variable bound here
    pub ty: RefCell<Option<Rc<Node>>>,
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
}

/// Equality ignores the type-checker cache: two binders are equal when the
/// binding header (name, location, declared type, value) is equal.
impl PartialEq for VarDef {
    fn eq(&self, other: &Self) -> bool {
        self.name == other.name
            && self.sloc == other.sloc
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
/// Every child is an `Rc<Node>`, so `Node::clone` is a refcount bump and
/// tree passes can share the subtrees they do not change.
#[derive(Clone, Debug)]
pub enum Expr {
    Natural(u64),
    Integer(i64),
    Double(f64),
    Bool(bool),
    Text(Rc<str>),
    /// `HH:MM:SS[.frac]` time literal, raw text preserved (frac verbatim)
    TimeLit(Rc<str>),
    /// `YYYY-MM-DD` date literal, raw text
    DateLit(Rc<str>),
    /// `±HH:MM` time zone literal, raw text (sign included)
    TimeZoneLit(Rc<str>),
    /// `YYYY-MM-DDTHH:MM:SS[.frac][±HH:MM]` date-time literal, raw text
    DateTimeLit(Rc<str>),

    /// Variable use: bound (def points at its binder) or free
    Var(Var),
    /// Builtin constant: `Natural/fold`, `List/map`, etc.
    /// Resolved against the builtin registry during type checking.
    Builtin(Rc<str>),

    /// `Natural` as an expression
    NaturalType,
    IntegerType,
    DoubleType,
    BoolType,
    TextType,
    /// `Bytes`
    BytesType,
    /// `Time` as an expression
    TimeType,
    /// `Date` as an expression
    DateType,
    /// `TimeZone` as an expression
    TimeZoneType,
    /// `Type` as an expression
    TypeType,
    /// `Kind` as an expression
    KindType,
    /// `Sort` as an expression
    SortType,

    /// `λ(x : T) -> e`
    /// The annotation lives in `binder.declared_type`.
    /// Body is Rc<Node> to allow sharing for evaluation
    Lambda {
        binder: Rc<VarDef>,
        body: Rc<Node>, // Rc for sharing during evaluation
    },

    /// `f x`
    App {
        func: Rc<Node>,
        arg: Rc<Node>,
    },

    /// `let x : T = v in e`
    /// The annotation lives in `binder.declared_type`, the bound value is
    /// shared between the node and `binder.value`.
    Let {
        binder: Rc<VarDef>,
        value: Rc<Node>,
        body: Rc<Node>,
    },

    /// `if c then t else e`
    If {
        condition: Rc<Node>,
        then_branch: Rc<Node>,
        else_branch: Rc<Node>,
    },

    /// `e : t`
    Annot {
        expr: Rc<Node>,
        type_annotation: Rc<Node>,
    },

    /// `assert : e : t`
    Assert {
        expr: Rc<Node>,
        type_annotation: Rc<Node>,
    },

    /// `assert : e ≡ t`
    AssertEquiv {
        left: Rc<Node>,
        right: Rc<Node>,
    },

    /// `forall(x : T) -> U` (also the desugared form of `T -> U`)
    /// The annotation lives in `binder.declared_type`.
    Forall {
        binder: Rc<VarDef>,
        body: Rc<Node>,
    },

    /// `x ∧ y` (combine records)
    Combine {
        left: Rc<Node>,
        right: Rc<Node>,
    },

    /// `merge handlers union` or `merge handlers union : T`
    Merge {
        handlers: Rc<Node>,
        union: Rc<Node>,
        annot: Option<Rc<Node>>,
    },

    /// `toMap record` or `toMap record : T`
    ToMap {
        record: Rc<Node>,
        annot: Option<Rc<Node>>,
    },

    /// `{ x = v, y = w }`
    Record(Vec<(Rc<str>, Rc<Node>)>),
    /// `{=}` - empty record literal
    EmptyRecord,
    /// `{ x : T, y : U }` - record type
    RecordType(Vec<(Rc<str>, Rc<Node>)>),

    /// `e.x`
    FieldAccess {
        record: Rc<Node>,
        field: Rc<str>,
    },

    /// `e.{ x, y, ... }` — multi-field projection
    ProjectByLabels {
        record: Rc<Node>,
        fields: Vec<Rc<str>>,
    },

    /// `e.(s)` — projection by (record) type
    ProjectByType {
        record: Rc<Node>,
        selector: Rc<Node>,
    },

    /// `e with k.ks… = v` (path components; `?` descends into an `Optional`)
    FieldModification {
        record: Rc<Node>,
        path: Vec<PathComponent>,
        value: Rc<Node>,
    },

    /// `[1, 2, 3]`
    ListLiteral(Vec<Rc<Node>>),
    /// `[] : List T`
    EmptyList(Rc<Node>),
    /// `List T` as a type
    ListType(Rc<Node>),
    /// `xs # x` (list append)
    ListAppend {
        list: Rc<Node>,
        element: Rc<Node>,
    },

    /// `Some x`
    OptionalSome(Rc<Node>),
    /// `None T` or `[] : Optional T`
    OptionalNone(Rc<Node>),
    /// `Optional T`
    OptionalType(Rc<Node>),

    /// `<Left : T | Right : U>.Left x` — carries the full union type so the
    /// literal is typed as the whole union, not a singleton. `value: None`
    /// for a bare alternative (`<Left | Right>.Left`).
    UnionLiteral {
        constructor: Rc<str>,
        value: Option<Rc<Node>>,
        union_type: Rc<Node>,
    },
    /// `<Left : T | Right : U>` — `None` payload is a bare alternative
    /// (`<Left | Right>`)
    UnionType(Vec<(Rc<str>, Option<Rc<Node>>)>),

    /// `T ⩓ U` (combine types)
    CombineTypes {
        left: Rc<Node>,
        right: Rc<Node>,
    },
    /// `T ≡ U` (type equivalence)
    TypeEquiv {
        left: Rc<Node>,
        right: Rc<Node>,
    },
    /// `x // y` (prefer)
    Prefer {
        left: Rc<Node>,
        right: Rc<Node>,
    },

    /// `List T` (desugared form)
    TypeApp {
        tycon: Rc<Node>,
        arg: Rc<Node>,
    },

    /// An import: `./path`, `env:VAR`, `https://…`, `missing`, with optional
    /// `sha256:…` hash and `as Text|Bytes|Location` mode. Stays in the AST
    /// until [`Context::resolve_imports`] replaces it with the fetched
    /// expression (the lib itself never performs I/O).
    Import(ImportExpr),
    /// `left ? right` — import alternative: resolve `left`, fall back to
    /// `right` on any resolution error. Handled by `resolve_imports`.
    ImportAlt {
        left: Rc<Node>,
        right: Rc<Node>,
    },

    And(Rc<Node>, Rc<Node>),
    Or(Rc<Node>, Rc<Node>),
    Not(Rc<Node>),

    Equal(Rc<Node>, Rc<Node>),
    NotEqual(Rc<Node>, Rc<Node>),
    Less(Rc<Node>, Rc<Node>),
    LessOrEqual(Rc<Node>, Rc<Node>),
    Greater(Rc<Node>, Rc<Node>),
    GreaterOrEqual(Rc<Node>, Rc<Node>),

    Add(Rc<Node>, Rc<Node>),
    Subtract(Rc<Node>, Rc<Node>),
    Multiply(Rc<Node>, Rc<Node>),
    Divide(Rc<Node>, Rc<Node>),
    Modulo(Rc<Node>, Rc<Node>),

    TextConcat(Rc<Node>, Rc<Node>),

    /// A string with interpolation: `"Hello ${name}"`
    /// Stored as a list of alternating text and expression parts
    InterpolatedText(Vec<InterpolationPart>),
    /// `0x"..."` bytes literal; raw hex content, case preserved
    Bytes(Rc<str>),
    /// A `Map k v` value (core extension type): a persistent ref-counted tree.
    /// Never produced by the parser, only by the `Map/*` builtins during
    /// normalization.
    Map(Rc<crate::map::PMap>),
}

/// Doubles compare by binary encoding (the standard's equivalence rule):
/// `NaN ≡ NaN`, and `+0.0 ≢ -0.0` (different bit patterns). All other
/// variants compare structurally, exactly like the former derived impl.
impl PartialEq for Expr {
    fn eq(&self, other: &Self) -> bool {
        use Expr::*;
        macro_rules! bin {
            ($a:expr, $b:expr, $V:ident) => {
                matches!(($a, $b), ($V(a0, a1), $V(b0, b1)) if a0 == b0 && a1 == b1)
            };
        }
        if bin!(self, other, And)
            || bin!(self, other, Or)
            || bin!(self, other, Equal)
            || bin!(self, other, NotEqual)
            || bin!(self, other, Less)
            || bin!(self, other, LessOrEqual)
            || bin!(self, other, Greater)
            || bin!(self, other, GreaterOrEqual)
            || bin!(self, other, Add)
            || bin!(self, other, Subtract)
            || bin!(self, other, Multiply)
            || bin!(self, other, Divide)
            || bin!(self, other, Modulo)
            || bin!(self, other, TextConcat)
        {
            return true;
        }
        match (self, other) {
            (Double(a), Double(b)) => a.to_bits() == b.to_bits() || (a.is_nan() && b.is_nan()),
            (Natural(a), Natural(b)) => a == b,
            (Integer(a), Integer(b)) => a == b,
            (Bool(a), Bool(b)) => a == b,
            (Text(a), Text(b)) => a == b,
            (Bytes(a), Bytes(b)) => a == b,
            (Map(a), Map(b)) => a == b,
            (TimeLit(a), TimeLit(b)) => a == b,
            (DateLit(a), DateLit(b)) => a == b,
            (TimeZoneLit(a), TimeZoneLit(b)) => a == b,
            (DateTimeLit(a), DateTimeLit(b)) => a == b,
            (Var(a), Var(b)) => a == b,
            (Builtin(a), Builtin(b)) => a == b,
            (NaturalType, NaturalType)
            | (IntegerType, IntegerType)
            | (DoubleType, DoubleType)
            | (BoolType, BoolType)
            | (TextType, TextType)
            | (BytesType, BytesType)
            | (TimeType, TimeType)
            | (DateType, DateType)
            | (TimeZoneType, TimeZoneType)
            | (TypeType, TypeType)
            | (KindType, KindType)
            | (SortType, SortType)
            | (EmptyRecord, EmptyRecord) => true,
            (
                Lambda {
                    binder: ab,
                    body: ay,
                },
                Lambda {
                    binder: bb,
                    body: by,
                },
            ) => ab == bb && ay == by,
            (App { func: af, arg: aa }, App { func: bf, arg: ba }) => af == bf && aa == ba,
            (
                Let {
                    binder: ab,
                    value: av,
                    body: ay,
                },
                Let {
                    binder: bb,
                    value: bv,
                    body: by,
                },
            ) => ab == bb && av == bv && ay == by,
            (
                If {
                    condition: ac,
                    then_branch: at,
                    else_branch: ae,
                },
                If {
                    condition: bc,
                    then_branch: bt,
                    else_branch: be,
                },
            ) => ac == bc && at == bt && ae == be,
            (
                Annot {
                    expr: ae,
                    type_annotation: at,
                },
                Annot {
                    expr: be,
                    type_annotation: bt,
                },
            ) => ae == be && at == bt,
            (
                Assert {
                    expr: ae,
                    type_annotation: at,
                },
                Assert {
                    expr: be,
                    type_annotation: bt,
                },
            ) => ae == be && at == bt,
            (
                AssertEquiv {
                    left: al,
                    right: ar,
                },
                AssertEquiv {
                    left: bl,
                    right: br,
                },
            ) => al == bl && ar == br,
            (
                Forall {
                    binder: ab,
                    body: ay,
                },
                Forall {
                    binder: bb,
                    body: by,
                },
            ) => ab == bb && ay == by,
            (
                Combine {
                    left: al,
                    right: ar,
                },
                Combine {
                    left: bl,
                    right: br,
                },
            ) => al == bl && ar == br,
            (
                Merge {
                    handlers: ah,
                    union: au,
                    annot: aa,
                },
                Merge {
                    handlers: bh,
                    union: bu,
                    annot: ba,
                },
            ) => ah == bh && au == bu && aa == ba,
            (
                ToMap {
                    record: ar,
                    annot: aa,
                },
                ToMap {
                    record: br,
                    annot: ba,
                },
            ) => ar == br && aa == ba,
            (Record(a), Record(b)) => a == b,
            (RecordType(a), RecordType(b)) => a == b,
            (
                FieldAccess {
                    record: ar,
                    field: af,
                },
                FieldAccess {
                    record: br,
                    field: bf,
                },
            ) => ar == br && af == bf,
            (
                ProjectByLabels {
                    record: ar,
                    fields: af,
                },
                ProjectByLabels {
                    record: br,
                    fields: bf,
                },
            ) => ar == br && af == bf,
            (
                ProjectByType {
                    record: ar,
                    selector: asel,
                },
                ProjectByType {
                    record: br,
                    selector: bsel,
                },
            ) => ar == br && asel == bsel,
            (
                FieldModification {
                    record: ar,
                    path: ap,
                    value: av,
                },
                FieldModification {
                    record: br,
                    path: bp,
                    value: bv,
                },
            ) => ar == br && ap == bp && av == bv,
            (ListLiteral(a), ListLiteral(b)) => a == b,
            (EmptyList(a), EmptyList(b)) => a == b,
            (ListType(a), ListType(b)) => a == b,
            (
                ListAppend {
                    list: al,
                    element: ae,
                },
                ListAppend {
                    list: bl,
                    element: be,
                },
            ) => al == bl && ae == be,
            (OptionalSome(a), OptionalSome(b)) => a == b,
            (OptionalNone(a), OptionalNone(b)) => a == b,
            (OptionalType(a), OptionalType(b)) => a == b,
            (
                UnionLiteral {
                    constructor: ac,
                    value: av,
                    union_type: au,
                },
                UnionLiteral {
                    constructor: bc,
                    value: bv,
                    union_type: bu,
                },
            ) => ac == bc && av == bv && au == bu,
            (UnionType(a), UnionType(b)) => a == b,
            (
                CombineTypes {
                    left: al,
                    right: ar,
                },
                CombineTypes {
                    left: bl,
                    right: br,
                },
            ) => al == bl && ar == br,
            (
                TypeEquiv {
                    left: al,
                    right: ar,
                },
                TypeEquiv {
                    left: bl,
                    right: br,
                },
            ) => al == bl && ar == br,
            (
                Prefer {
                    left: al,
                    right: ar,
                },
                Prefer {
                    left: bl,
                    right: br,
                },
            ) => al == bl && ar == br,
            (TypeApp { tycon: at, arg: aa }, TypeApp { tycon: bt, arg: ba }) => {
                at == bt && aa == ba
            }
            (Import(a), Import(b)) => a == b,
            (
                ImportAlt {
                    left: al,
                    right: ar,
                },
                ImportAlt {
                    left: bl,
                    right: br,
                },
            ) => al == bl && ar == br,
            (Not(a), Not(b)) => a == b,
            (InterpolatedText(a), InterpolatedText(b)) => a == b,
            _ => false,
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
    Expr(Rc<Node>), // Rc for potential sharing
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
            InterpolationPart::Text(s) => write!(f, "{}", s),
            InterpolationPart::Expr(node) => write!(f, "${{{}}}", node),
        }
    }
}

/// Does this expression need parentheses when used as the operand of a
/// postfix operator (`.x`, `.{…}`, `.(s)`, application)?
fn postfix_operand_needs_parens(expr: &Expr) -> bool {
    !matches!(
        expr,
        Expr::Natural(_)
            | Expr::Integer(_)
            | Expr::Double(_)
            | Expr::Bool(_)
            | Expr::Text(_)
            | Expr::Bytes(_)
            | Expr::Map(_)
            | Expr::TimeLit(_)
            | Expr::DateLit(_)
            | Expr::TimeZoneLit(_)
            | Expr::DateTimeLit(_)
            | Expr::Var(_)
            | Expr::Builtin(_)
            | Expr::NaturalType
            | Expr::IntegerType
            | Expr::DoubleType
            | Expr::BoolType
            | Expr::TextType
            | Expr::BytesType
            | Expr::TimeType
            | Expr::DateType
            | Expr::TimeZoneType
            | Expr::TypeType
            | Expr::KindType
            | Expr::SortType
            | Expr::App { .. }
            | Expr::FieldAccess { .. }
            | Expr::ProjectByLabels { .. }
            | Expr::ProjectByType { .. }
            | Expr::Record(_)
            | Expr::EmptyRecord
            | Expr::RecordType(_)
            | Expr::ListLiteral(_)
            | Expr::EmptyList(_)
            | Expr::ListType(_)
            | Expr::OptionalType(_)
            | Expr::UnionType(_)
            | Expr::UnionLiteral { .. }
            | Expr::OptionalSome(_)
            | Expr::OptionalNone(_)
            | Expr::InterpolatedText(_)
            | Expr::Import(_)
    )
}

/// Render a postfix operand, parenthesizing it when needed
fn fmt_postfix_operand(expr: &Node, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
    if postfix_operand_needs_parens(&expr.expr) {
        write!(f, "({})", expr)
    } else {
        write!(f, "{}", expr)
    }
}

impl Display for Expr {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            // Literals
            Expr::Natural(n) => write!(f, "{}", n),
            Expr::Integer(n) => write!(f, "{}", n),
            Expr::Double(n) => {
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
            Expr::Bool(b) => write!(f, "{}", if *b { "True" } else { "False" }),
            Expr::Bytes(h) => write!(f, "0x\"{}\"", h),
            Expr::Map(m) => {
                write!(f, "<map ")?;
                for (i, (k, v)) in m.iter().iter().enumerate() {
                    if i > 0 {
                        write!(f, ", ")?;
                    }
                    match k {
                        crate::map::MapKey::Text(t) => write!(f, "\"{}\"", t)?,
                        crate::map::MapKey::Natural(n) => write!(f, "{}", n)?,
                    }
                    write!(f, " = {}", v)?;
                }
                write!(f, ">")
            }
            Expr::Text(s) => write!(f, "\"{}\"", s),
            Expr::TimeLit(t) => write!(f, "{}", t),
            Expr::DateLit(d) => write!(f, "{}", d),
            Expr::TimeZoneLit(z) => write!(f, "{}", z),
            Expr::DateTimeLit(dt) => write!(f, "{}", dt),

            // Variables
            Expr::Var(var) => write!(f, "{}", var),
            Expr::Builtin(name) => write!(f, "{}", name),

            // Primitive types
            Expr::NaturalType => write!(f, "Natural"),
            Expr::IntegerType => write!(f, "Integer"),
            Expr::DoubleType => write!(f, "Double"),
            Expr::BoolType => write!(f, "Bool"),
            Expr::BytesType => write!(f, "Bytes"),
            Expr::TextType => write!(f, "Text"),
            Expr::TimeType => write!(f, "Time"),
            Expr::DateType => write!(f, "Date"),
            Expr::TimeZoneType => write!(f, "TimeZone"),
            Expr::TypeType => write!(f, "Type"),
            Expr::KindType => write!(f, "Kind"),
            Expr::SortType => write!(f, "Sort"),

            // Lambda
            Expr::Lambda { binder, body } => {
                write!(f, "\\{}", binder.name)?;
                if let Some(ty) = &binder.declared_type {
                    write!(f, " : {}", ty)?;
                }
                write!(f, " -> {}", body)
            }

            // Application - need parens for precedence
            Expr::App { func, arg } => {
                fmt_postfix_operand(func, f)?;
                write!(f, " {}", arg)
            }

            // Let
            Expr::Let {
                binder,
                value,
                body,
            } => {
                write!(f, "let {} = ", binder.name)?;
                if let Some(ty) = &binder.declared_type {
                    write!(f, "({} : {}) ", value, ty)?;
                } else {
                    write!(f, "{} ", value)?;
                }
                write!(f, "in {}", body)
            }

            // If
            Expr::If {
                condition,
                then_branch,
                else_branch,
            } => {
                write!(
                    f,
                    "if {} then {} else {}",
                    condition, then_branch, else_branch
                )
            }

            // Annotations
            Expr::Annot {
                expr,
                type_annotation,
            } => {
                write!(f, "({} : {})", expr, type_annotation)
            }
            Expr::Assert {
                expr,
                type_annotation,
            } => {
                write!(f, "assert : {} : {}", expr, type_annotation)
            }
            Expr::AssertEquiv { left, right } => {
                write!(f, "assert : {} ≡ {}", left, right)
            }

            // Forall
            Expr::Forall { binder, body } => {
                write!(f, "forall {}", binder.name)?;
                if let Some(ty) = &binder.declared_type {
                    write!(f, " : {}", ty)?;
                }
                write!(f, " -> {}", body)
            }

            // Combine
            Expr::Combine { left, right } => {
                write!(f, "{} ∧ {}", left, right)
            }

            // Merge (keyword)
            Expr::Merge {
                handlers,
                union,
                annot,
            } => {
                write!(f, "merge {} {}", handlers, union)?;
                if let Some(ty) = annot {
                    write!(f, " : {}", ty)?;
                }
                Ok(())
            }

            // toMap
            Expr::ToMap { record, annot } => {
                write!(f, "toMap {}", record)?;
                if let Some(ty) = annot {
                    write!(f, " : {}", ty)?;
                }
                Ok(())
            }

            // Records. A field whose value is a record literal is printed in
            // dotted form (`b.c = 10`) when the record has more than one
            // field — matching the reference pretty-printer's output.
            Expr::Record(fields) => {
                write!(f, "{{ ")?;
                for (i, (name, value)) in fields.iter().enumerate() {
                    if i > 0 {
                        write!(f, ", ")?;
                    }
                    if fields.len() > 1 {
                        write!(f, "{}", dotted_field(name, value))?;
                    } else {
                        write!(f, "{} = {}", name, value)?;
                    }
                }
                write!(f, " }}")
            }
            Expr::EmptyRecord => write!(f, "{{=}}"),
            Expr::RecordType(fields) => {
                if fields.is_empty() {
                    return write!(f, "{{}}");
                }
                write!(f, "{{ ")?;
                for (i, (name, ty)) in fields.iter().enumerate() {
                    if i > 0 {
                        write!(f, ", ")?;
                    }
                    write!(f, "{} : {}", name, ty)?;
                }
                write!(f, " }}")
            }

            // Field access
            Expr::FieldAccess { record, field } => {
                fmt_postfix_operand(record, f)?;
                write!(f, ".{}", field)
            }

            // Projections
            Expr::ProjectByLabels { record, fields } => {
                fmt_postfix_operand(record, f)?;
                write!(f, ".{{ ")?;
                for (i, field) in fields.iter().enumerate() {
                    if i > 0 {
                        write!(f, ", ")?;
                    }
                    write!(f, "{}", field)?;
                }
                write!(f, " }}")
            }
            Expr::ProjectByType { record, selector } => {
                fmt_postfix_operand(record, f)?;
                write!(f, ".({})", selector)
            }

            // Field modification
            Expr::FieldModification {
                record,
                path,
                value,
            } => {
                write!(f, "{} with ", record)?;
                for (i, c) in path.iter().enumerate() {
                    if i > 0 {
                        write!(f, ".")?;
                    }
                    write!(f, "{}", c)?;
                }
                write!(f, " = {}", value)
            }

            // Lists
            Expr::ListLiteral(elements) => {
                write!(f, "[")?;
                for (i, elem) in elements.iter().enumerate() {
                    if i > 0 {
                        write!(f, ", ")?;
                    }
                    write!(f, "{}", elem)?;
                }
                write!(f, "]")
            }
            Expr::EmptyList(ty) => match &ty.expr {
                // normalized form unwraps to the element type; a raw parsed
                // annotation (`List T`) is printed as-is, hence the doubled
                // `List` in parser output — matches the reference impl
                Expr::ListType(e) => write!(f, "[] : List {}", e),
                _ => write!(f, "[] : List {}", ty),
            },
            Expr::ListType(ty) => write!(f, "List {}", ty),
            Expr::ListAppend { list, element } => {
                write!(f, "{} ⫽ {}", list, element)
            }

            // Optional
            Expr::OptionalSome(value) => write!(f, "Some {}", value),
            Expr::OptionalNone(ty) => write!(f, "None {}", ty),
            Expr::OptionalType(ty) => write!(f, "Optional {}", ty),

            // Union
            Expr::UnionLiteral {
                constructor,
                value,
                union_type,
            } => {
                write!(f, "{}.{}", union_type, constructor)?;
                if let Some(v) = value {
                    write!(f, " {}", v)?;
                }
                Ok(())
            }
            Expr::UnionType(variants) => {
                write!(f, "<")?;
                for (i, (name, ty)) in variants.iter().enumerate() {
                    if i > 0 {
                        write!(f, " | ")?;
                    }
                    match ty {
                        Some(t) => write!(f, "{} : {}", name, t)?,
                        None => write!(f, "{}", name)?,
                    }
                }
                write!(f, ">")
            }

            // Type operators
            Expr::CombineTypes { left, right } => {
                write!(f, "{} ⩓ {}", left, right)
            }
            Expr::TypeEquiv { left, right } => {
                write!(f, "{} ≡ {}", left, right)
            }
            Expr::TypeApp { tycon, arg } => {
                write!(f, "{} {}", tycon, arg)
            }

            // Imports
            Expr::Import(imp) => {
                write!(f, "{}", imp.kind)?;
                if let Some(hash) = &imp.hash {
                    write!(f, " sha256:{}", hash)?;
                }
                if let Some(mode) = &imp.mode {
                    write!(f, " as {}", mode)?;
                }
                Ok(())
            }
            Expr::ImportAlt { left, right } => write!(f, "{} ? {}", left, right),

            // Boolean operators
            Expr::And(left, right) => write!(f, "{} && {}", left, right),
            Expr::Or(left, right) => write!(f, "{} || {}", left, right),
            Expr::Not(operand) => write!(f, "!{}", operand),

            // Comparison
            Expr::Equal(left, right) => write!(f, "{} == {}", left, right),
            Expr::NotEqual(left, right) => write!(f, "{} != {}", left, right),
            Expr::Less(left, right) => write!(f, "{} < {}", left, right),
            Expr::LessOrEqual(left, right) => write!(f, "{} <= {}", left, right),
            Expr::Greater(left, right) => write!(f, "{} > {}", left, right),
            Expr::GreaterOrEqual(left, right) => write!(f, "{} >= {}", left, right),

            // Arithmetic
            Expr::Add(left, right) => write!(f, "{} + {}", left, right),
            Expr::Subtract(left, right) => write!(f, "{} - {}", left, right),
            Expr::Multiply(left, right) => write!(f, "{} * {}", left, right),
            Expr::Divide(left, right) => write!(f, "{} / {}", left, right),
            Expr::Modulo(left, right) => write!(f, "{} % {}", left, right),

            // Text
            Expr::TextConcat(left, right) => write!(f, "{} ++ {}", left, right),

            // String interpolation
            Expr::InterpolatedText(parts) => {
                write!(f, "\"")?;
                for part in parts {
                    write!(f, "{}", part)?;
                }
                write!(f, "\"")
            }

            // Prefer
            Expr::Prefer { left, right } => write!(f, "{} // {}", left, right),
        }
    }
}

/// A node in the Dhall AST: `sloc` and `expr`.
#[derive(Clone, Debug, PartialEq)]
pub struct Node {
    pub sloc: SLoc,
    pub expr: Expr,
}

impl Node {
    /// Create a new node
    pub fn new(expr: Expr, sloc: SLoc) -> Self {
        Self { sloc, expr }
    }

    pub fn natural(value: u64, sloc: SLoc) -> Self {
        Self::new(Expr::Natural(value), sloc)
    }

    pub fn integer(value: i64, sloc: SLoc) -> Self {
        Self::new(Expr::Integer(value), sloc)
    }

    pub fn double(value: f64, sloc: SLoc) -> Self {
        Self::new(Expr::Double(value), sloc)
    }

    pub fn bool(value: bool, sloc: SLoc) -> Self {
        Self::new(Expr::Bool(value), sloc)
    }

    pub fn text(value: Rc<str>, sloc: SLoc) -> Self {
        Self::new(Expr::Text(value), sloc)
    }

    /// A free variable (no binder); bound variables are built by the parser
    /// with a proper `Var` including its def link.
    pub fn var(name: Rc<str>, sloc: SLoc) -> Self {
        Self::new(Expr::Var(Var::free(name)), sloc)
    }

    /// A lambda; the annotation (if any) lives in `binder.declared_type`
    pub fn lambda(binder: Rc<VarDef>, body: Rc<Node>, sloc: SLoc) -> Self {
        Self::new(Expr::Lambda { binder, body }, sloc)
    }

    pub fn app(func: Node, arg: Node, sloc: SLoc) -> Self {
        Self::new(
            Expr::App {
                func: Rc::new(func),
                arg: Rc::new(arg),
            },
            sloc,
        )
    }

    /// A let binding; the annotation (if any) lives in `binder.declared_type`,
    /// the bound value is shared with `binder.value`.
    pub fn let_binding(binder: Rc<VarDef>, value: Rc<Node>, body: Node, sloc: SLoc) -> Self {
        Self::new(
            Expr::Let {
                binder,
                value,
                body: Rc::new(body),
            },
            sloc,
        )
    }

    pub fn if_then_else(condition: Node, then_branch: Node, else_branch: Node, sloc: SLoc) -> Self {
        Self::new(
            Expr::If {
                condition: Rc::new(condition),
                then_branch: Rc::new(then_branch),
                else_branch: Rc::new(else_branch),
            },
            sloc,
        )
    }

    pub fn annot(expr: Node, type_annotation: Node, sloc: SLoc) -> Self {
        Self::new(
            Expr::Annot {
                expr: Rc::new(expr),
                type_annotation: Rc::new(type_annotation),
            },
            sloc,
        )
    }

    pub fn combine(left: Node, right: Node, sloc: SLoc) -> Self {
        Self::new(
            Expr::Combine {
                left: Rc::new(left),
                right: Rc::new(right),
            },
            sloc,
        )
    }

    pub fn record(fields: Vec<(Rc<str>, Rc<Node>)>, sloc: SLoc) -> Self {
        Self::new(Expr::Record(fields), sloc)
    }

    pub fn field_access(record: Node, field: Rc<str>, sloc: SLoc) -> Self {
        Self::new(
            Expr::FieldAccess {
                record: Rc::new(record),
                field,
            },
            sloc,
        )
    }

    /// `record with path = value`
    pub fn field_modification(
        record: Node,
        path: Vec<PathComponent>,
        value: Node,
        sloc: SLoc,
    ) -> Self {
        Self::new(
            Expr::FieldModification {
                record: Rc::new(record),
                path,
                value: Rc::new(value),
            },
            sloc,
        )
    }

    /// A forall; the annotation (if any) lives in `binder.declared_type`
    pub fn forall(binder: Rc<VarDef>, body: Node, sloc: SLoc) -> Self {
        Self::new(
            Expr::Forall {
                binder,
                body: Rc::new(body),
            },
            sloc,
        )
    }

    pub fn import(import: ImportExpr, sloc: SLoc) -> Self {
        Self::new(Expr::Import(import), sloc)
    }

    pub fn import_alt(left: Node, right: Node, sloc: SLoc) -> Self {
        Self::new(
            Expr::ImportAlt {
                left: Rc::new(left),
                right: Rc::new(right),
            },
            sloc,
        )
    }

    pub fn binary_op(op: BinaryOp, left: Node, right: Node, sloc: SLoc) -> Self {
        match op {
            BinaryOp::And => Self::new(Expr::And(Rc::new(left), Rc::new(right)), sloc),
            BinaryOp::Or => Self::new(Expr::Or(Rc::new(left), Rc::new(right)), sloc),
            BinaryOp::Equal => Self::new(Expr::Equal(Rc::new(left), Rc::new(right)), sloc),
            BinaryOp::NotEqual => Self::new(Expr::NotEqual(Rc::new(left), Rc::new(right)), sloc),
            BinaryOp::Less => Self::new(Expr::Less(Rc::new(left), Rc::new(right)), sloc),
            BinaryOp::LessOrEqual => {
                Self::new(Expr::LessOrEqual(Rc::new(left), Rc::new(right)), sloc)
            }
            BinaryOp::Greater => Self::new(Expr::Greater(Rc::new(left), Rc::new(right)), sloc),
            BinaryOp::GreaterOrEqual => {
                Self::new(Expr::GreaterOrEqual(Rc::new(left), Rc::new(right)), sloc)
            }
            BinaryOp::Add => Self::new(Expr::Add(Rc::new(left), Rc::new(right)), sloc),
            BinaryOp::Subtract => Self::new(Expr::Subtract(Rc::new(left), Rc::new(right)), sloc),
            BinaryOp::Multiply => Self::new(Expr::Multiply(Rc::new(left), Rc::new(right)), sloc),
            BinaryOp::Divide => Self::new(Expr::Divide(Rc::new(left), Rc::new(right)), sloc),
            BinaryOp::Modulo => Self::new(Expr::Modulo(Rc::new(left), Rc::new(right)), sloc),
            BinaryOp::Concat => Self::new(Expr::TextConcat(Rc::new(left), Rc::new(right)), sloc),
            BinaryOp::Prefer => Self::new(
                Expr::Prefer {
                    left: Rc::new(left),
                    right: Rc::new(right),
                },
                sloc,
            ),
        }
    }

    pub fn unary_op(op: UnaryOp, operand: Node, sloc: SLoc) -> Self {
        match op {
            UnaryOp::Not => Self::new(Expr::Not(Rc::new(operand)), sloc),
        }
    }
}

impl Display for Node {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(f, "{}", self.expr)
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
    Prefer,
}

/// Unary operators
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UnaryOp {
    Not,
}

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
        match self.lexer.next() {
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
    fn do_parse_file(&mut self) -> Result<Node, Error> {
        let expr = self.do_parse_expr()?;
        if let Some(tok) = self.current_cloned() {
            return Err(Error::Parse(
                self.sloc(),
                format!("unexpected trailing token: {}", tok),
            ));
        }
        Ok(expr)
    }

    fn do_parse_expr(&mut self) -> Result<Node, Error> {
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
    fn parse_expr_lowest(&mut self) -> Result<Node, Error> {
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
            let sloc = expr.sloc.clone();
            expr = Node::import_alt(expr, right, sloc);
        }

        // Type annotation binds loosest of all: `e : T` wraps the whole
        // expression (e.g. `1 + 1 : Natural` annotates the sum).
        // Right-associative/nestable via recursion.
        if self.consume(Tok::Colon) {
            let ty = self.do_parse_expr()?;
            let sloc = expr.sloc.clone();
            return Ok(Node::annot(expr, ty, sloc));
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
    fn parse_expr_arrow(&mut self) -> Result<Node, Error> {
        let expr = self.parse_expr_type_ops()?;

        if self.consume(Tok::Arrow) {
            let mut binder = VarDef::new(Rc::from("_"), expr.sloc.clone());
            Rc::get_mut(&mut binder).unwrap().declared_type = Some(Rc::new(expr));
            self.push_binder(binder.clone());
            let body = self.parse_expr_arrow()?;
            self.pop_binder();
            let sloc = binder.sloc.clone();
            return Ok(Node::forall(binder, body, sloc));
        }

        Ok(expr)
    }

    /// Parse type-level operators: combine (∧), equivalence (≡), combineTypes (⩓)
    /// These have the same precedence and are left-associative
    fn parse_expr_type_ops(&mut self) -> Result<Node, Error> {
        let mut expr = self.parse_expr_prefer()?;

        loop {
            match self.current() {
                Some(Tok::Combine) => {
                    self.advance();
                    let right = self.parse_expr_prefer()?;
                    let sloc = expr.sloc.clone();
                    expr = Node::combine(expr, right, sloc);
                }
                Some(Tok::Equiv) => {
                    self.advance();
                    let right = self.parse_expr_prefer()?;
                    let sloc = expr.sloc.clone();
                    expr = Node::new(
                        Expr::TypeEquiv {
                            left: Rc::new(expr),
                            right: Rc::new(right),
                        },
                        sloc,
                    );
                }
                Some(Tok::CombineTypes) => {
                    self.advance();
                    let right = self.parse_expr_prefer()?;
                    let sloc = expr.sloc.clone();
                    expr = Node::new(
                        Expr::CombineTypes {
                            left: Rc::new(expr),
                            right: Rc::new(right),
                        },
                        sloc,
                    );
                }
                _ => break,
            }
        }

        Ok(expr)
    }

    /// Parse prefer and logical operators: prefer (//), OR (||), AND (&&)
    fn parse_expr_prefer(&mut self) -> Result<Node, Error> {
        let mut expr = self.parse_expr_comparison()?;

        loop {
            match self.current() {
                Some(Tok::Prefer) => {
                    self.advance();
                    let right = self.parse_expr_comparison()?;
                    let sloc = expr.sloc.clone();
                    expr = Node::new(
                        Expr::Prefer {
                            left: Rc::new(expr),
                            right: Rc::new(right),
                        },
                        sloc,
                    );
                }
                Some(Tok::LogicalOr) => {
                    self.advance();
                    let right = self.parse_expr_comparison()?;
                    let sloc = expr.sloc.clone();
                    expr = Node::binary_op(BinaryOp::Or, expr, right, sloc);
                }
                Some(Tok::LogicalAnd) => {
                    self.advance();
                    let right = self.parse_expr_comparison()?;
                    let sloc = expr.sloc.clone();
                    expr = Node::binary_op(BinaryOp::And, expr, right, sloc);
                }
                _ => break,
            }
        }

        Ok(expr)
    }

    /// Parse concatenation expressions
    fn parse_expr_concat(&mut self) -> Result<Node, Error> {
        let mut expr = self.parse_expr_add()?;

        loop {
            match self.current() {
                Some(Tok::Concat) => {
                    self.advance();
                    let right = self.parse_expr_add()?;
                    let sloc = expr.sloc.clone();
                    expr = Node::binary_op(BinaryOp::Concat, expr, right, sloc);
                }
                Some(Tok::ListAppend) => {
                    self.advance();
                    let right = self.parse_expr_add()?;
                    let sloc = expr.sloc.clone();
                    expr = Node::new(
                        Expr::ListAppend {
                            list: Rc::new(expr),
                            element: Rc::new(right),
                        },
                        sloc,
                    );
                }
                _ => break,
            }
        }

        Ok(expr)
    }

    /// Parse comparison expressions: ==, !=, <, <=, >, >=
    fn parse_expr_comparison(&mut self) -> Result<Node, Error> {
        let mut expr = self.parse_expr_concat()?;

        loop {
            let op = match self.current() {
                Some(Tok::Equal) => Some(BinaryOp::Equal),
                Some(Tok::NotEqual) => Some(BinaryOp::NotEqual),
                Some(Tok::Less) => Some(BinaryOp::Less),
                Some(Tok::LessOrEqual) => Some(BinaryOp::LessOrEqual),
                Some(Tok::Greater) => Some(BinaryOp::Greater),
                Some(Tok::GreaterOrEqual) => Some(BinaryOp::GreaterOrEqual),
                _ => break,
            };

            if let Some(binary_op) = op {
                self.advance();
                let right = self.parse_expr_concat()?;
                let sloc = expr.sloc.clone();
                expr = Node::binary_op(binary_op, expr, right, sloc);
            } else {
                break;
            }
        }

        Ok(expr)
    }

    /// Parse arithmetic expressions: addition, subtraction, multiplication, division, modulo
    /// These are left-associative with multiplication having higher precedence than addition
    fn parse_expr_add(&mut self) -> Result<Node, Error> {
        let mut expr = self.parse_expr_mult()?;

        // Handle addition and subtraction
        loop {
            let op = match self.current() {
                Some(Tok::Plus) => {
                    self.advance();
                    BinaryOp::Add
                }
                Some(Tok::Minus) => {
                    self.advance();
                    BinaryOp::Subtract
                }
                _ => break,
            };
            let right = self.parse_expr_mult()?;
            let sloc = expr.sloc.clone();
            expr = Node::binary_op(op, expr, right, sloc);
        }

        Ok(expr)
    }

    /// Parse multiplicative expressions: multiplication, division, modulo
    fn parse_expr_mult(&mut self) -> Result<Node, Error> {
        let mut expr = self.parse_expr_unary()?;

        // Handle multiplication, division, modulo
        loop {
            let op = match self.current() {
                Some(Tok::Multiply) => {
                    self.advance();
                    BinaryOp::Multiply
                }
                Some(Tok::Divide) => {
                    self.advance();
                    BinaryOp::Divide
                }
                Some(Tok::Modulo) => {
                    self.advance();
                    BinaryOp::Modulo
                }
                _ => break,
            };
            let right = self.parse_expr_unary()?;
            let sloc = expr.sloc.clone();
            expr = Node::binary_op(op, expr, right, sloc);
        }

        Ok(expr)
    }

    /// Parse unary expressions
    fn parse_expr_unary(&mut self) -> Result<Node, Error> {
        if self.consume(Tok::LogicalNot) {
            let sloc = self.sloc();
            let operand = self.parse_expr_unary()?;
            return Ok(Node::unary_op(UnaryOp::Not, operand, sloc));
        }

        self.parse_expr_postfix()
    }

    /// Parse a select expression: a primary followed by field accesses /
    /// projections only (no application). This is the operand level of
    /// `merge`/`toMap`, so `merge h cfg.a` is `merge h (cfg.a)`.
    fn parse_expr_select(&mut self) -> Result<Node, Error> {
        let mut expr = self.parse_expr_primary()?;
        while self.consume(Tok::Dot) {
            let sloc = expr.sloc.clone();
            expr = self.parse_dot_suffix(expr, sloc)?;
        }
        Ok(expr)
    }

    /// Parse one `.`-suffix onto `expr`: a field access (`.x`), a multi-field
    /// projection (`.{ x, y }`) or a projection by type (`.(s)`)
    fn parse_dot_suffix(&mut self, expr: Node, sloc: SLoc) -> Result<Node, Error> {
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
                Ok(Node::new(
                    Expr::ProjectByLabels {
                        record: Rc::new(expr),
                        fields,
                    },
                    sloc,
                ))
            }
            Some(Tok::LParen) => {
                self.advance();
                let selector = self.do_parse_expr()?;
                self.expect(Tok::RParen)?;
                Ok(Node::new(
                    Expr::ProjectByType {
                        record: Rc::new(expr),
                        selector: Rc::new(selector),
                    },
                    sloc,
                ))
            }
            _ => {
                let field = self.expect_label("field name")?;
                Ok(Node::field_access(expr, field, sloc))
            }
        }
    }

    /// Parse postfix expressions (application, `with`, annotations, etc.)
    fn parse_expr_postfix(&mut self) -> Result<Node, Error> {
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
                let value = self.parse_expr_type_ops()?;
                let sloc = expr.sloc.clone();
                expr = Node::field_modification(expr, path, value, sloc);
            }
            self.with_expr = true;
            return Ok(expr);
        }

        // Handle application (left associative); the argument is an
        // import-expression, so field access binds tighter: `f x.y` is
        // `f (x.y)`, not `(f x).y`
        while self.is_expr_primary() {
            let arg = self.parse_expr_completion()?;
            let sloc = expr.sloc.clone();
            expr = Node::app(expr, arg, sloc);
        }

        Ok(expr)
    }

    /// Parse a completion expression: `T::r` desugars to
    /// `(T.default ⫽ r) : T.Type`, per the standard.
    fn parse_expr_completion(&mut self) -> Result<Node, Error> {
        let expr = self.parse_expr_select()?;
        if !self.consume(Tok::DoubleColon) {
            return Ok(expr);
        }
        let sloc = expr.sloc.clone();
        let right = self.parse_expr_select()?;
        let default = Node::field_access(expr.clone(), Rc::from("default"), sloc.clone());
        let ty = Node::field_access(expr, Rc::from("Type"), sloc.clone());
        Ok(Node::annot(
            Node::new(
                Expr::Prefer {
                    left: Rc::new(default),
                    right: Rc::new(right),
                },
                sloc.clone(),
            ),
            ty,
            sloc,
        ))
    }

    /// Check if current token starts a primary expression
    fn is_expr_primary(&self) -> bool {
        matches!(
            self.current(),
            Some(
                Tok::Id(_) |
                Tok::StrLit(_) |
                Tok::StrLitMl(_) |
                Tok::InterpolationStart |
                Tok::NaturalLit(_) |
                Tok::IntegerLit(_) |
                Tok::DoubleLit(_) |
                Tok::BoolLit(_) |
                Tok::TimeLit(_) |
                Tok::DateLit(_) |
                Tok::TimeZoneLit(_) |
                Tok::DateTimeLit(_) |
                Tok::TimeTzLit(_) |
                Tok::True |
                Tok::False |
                Tok::Lambda |
                Tok::Backslash |
                Tok::Some |
                Tok::None |
                Tok::Merge |
                Tok::ToMap |
                Tok::Less |  // `<` can start a union type
                Tok::LParen |
                Tok::LBracket |
                Tok::LBrace |
                Tok::ImportPath(_) |
                Tok::EnvImport(_) |
                Tok::Missing
            )
        )
    }

    /// Build an import node from its kind, then attach postfix modifiers:
    /// `sha256:…` hash and `as Text|Bytes|Location` mode.
    fn parse_import(&mut self, kind: ImportKind, sloc: SLoc) -> Result<Node, Error> {
        let mut import = ImportExpr {
            kind,
            hash: None,
            mode: None,
        };
        loop {
            match self.current_cloned() {
                Some(Tok::ImportHash(h)) => {
                    self.advance();
                    import.hash = Some(h);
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
        Ok(Node::import(import, sloc))
    }

    /// Parse primary expressions (literals, variables, parenthesized, etc.)
    fn parse_expr_primary(&mut self) -> Result<Node, Error> {
        let sloc = self.sloc();
        let current = self.current_cloned();

        // Handle negative numeric literals
        if let Some(Tok::Minus) = current {
            self.advance();
            let next = self.current_cloned();
            match &next {
                Some(Tok::NaturalLit(n)) => {
                    self.advance();
                    return Ok(Node::integer(-(*n as i64), sloc));
                }
                Some(Tok::IntegerLit(n)) => {
                    self.advance();
                    return Ok(Node::integer(-n, sloc));
                }
                Some(Tok::DoubleLit(n)) => {
                    self.advance();
                    return Ok(Node::double(-n, sloc));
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
                Ok(Node::natural(*n, sloc))
            }
            Some(Tok::IntegerLit(n)) => {
                self.advance();
                Ok(Node::integer(*n, sloc))
            }
            Some(Tok::BytesLit(h)) => {
                self.advance();
                Ok(Node::new(Expr::Bytes(h.clone()), sloc))
            }
            Some(Tok::DoubleLit(n)) => {
                self.advance();
                Ok(Node::double(*n, sloc))
            }
            Some(Tok::BoolLit(b)) => {
                self.advance();
                Ok(Node::bool(*b, sloc))
            }
            Some(Tok::TimeLit(t)) => {
                self.advance();
                Ok(Node::new(Expr::TimeLit(t.clone()), sloc))
            }
            Some(Tok::DateLit(d)) => {
                self.advance();
                Ok(Node::new(Expr::DateLit(d.clone()), sloc))
            }
            Some(Tok::TimeZoneLit(z)) => {
                self.advance();
                Ok(Node::new(Expr::TimeZoneLit(z.clone()), sloc))
            }
            Some(Tok::DateTimeLit(dt)) => {
                self.advance();
                Ok(Node::new(Expr::DateTimeLit(dt.clone()), sloc))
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
                Ok(Node::record(
                    alloc::vec![
                        (
                            Rc::from("time"),
                            Rc::new(Node::new(Expr::TimeLit(time), sloc.clone()))
                        ),
                        (
                            Rc::from("timeZone"),
                            Rc::new(Node::new(Expr::TimeZoneLit(tz), sloc.clone()))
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
                    Ok(Node::new(Expr::InterpolatedText(parts), sloc))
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
                                Ok(Node::text(Rc::from(out.as_str()), sloc))
                            } else {
                                Ok(Node::text(s, sloc))
                            }
                        }
                        _ => unreachable!("plain string always has one text chunk"),
                    }
                }
            }
            Some(Tok::True) => {
                self.advance();
                Ok(Node::bool(true, sloc))
            }
            Some(Tok::False) => {
                self.advance();
                Ok(Node::bool(false, sloc))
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
                Ok(Node::new(
                    Expr::Var(self.make_var_indexed(name.clone(), index)),
                    sloc,
                ))
            }
            Some(Tok::Some) => {
                self.advance();
                // import-expression argument: `Some x.y` is `Some (x.y)`
                let value = self.parse_expr_completion()?;
                Ok(Node::new(Expr::OptionalSome(Rc::new(value)), sloc))
            }
            Some(Tok::None) => {
                self.advance();
                // `None T` carries its type argument; bare `None` is kept as a
                // builtin constant so the checker can type it as
                // `forall (a : Type) -> Optional a` (e.g. in `None : Optional T`)
                if self.is_expr_primary() {
                    let ty = self.parse_expr_completion()?;
                    Ok(Node::new(Expr::OptionalNone(Rc::new(ty)), sloc))
                } else {
                    Ok(Node::new(Expr::Builtin(Rc::from("None")), sloc))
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
                Ok(Node::new(
                    Expr::Merge {
                        handlers: Rc::new(handlers),
                        union: Rc::new(union),
                        annot,
                    },
                    sloc,
                ))
            }
            Some(Tok::ToMap) => {
                self.advance();
                let record = self.parse_expr_completion()?;
                let annot = if self.consume(Tok::Colon) {
                    Some(Rc::new(self.do_parse_expr()?))
                } else {
                    None
                };
                Ok(Node::new(
                    Expr::ToMap {
                        record: Rc::new(record),
                        annot,
                    },
                    sloc,
                ))
            }
            Some(Tok::LParen) => {
                self.advance();
                let expr = self.do_parse_expr()?;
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
                let kind = if p.starts_with("http://") || p.starts_with("https://") {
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
    fn parse_lambda_common(&mut self, sloc: SLoc) -> Result<Node, Error> {
        let has_paren = self.consume(Tok::LParen);
        let (param_sloc, param) = self.expect_id_at("lambda parameter")?;
        let mut binder = VarDef::new(param, param_sloc);

        if self.consume(Tok::Colon) {
            let ty = if has_paren {
                self.do_parse_expr()?
            } else {
                self.parse_expr_type_ops()?
            };
            Rc::get_mut(&mut binder).unwrap().declared_type = Some(Rc::new(ty));
        }

        if has_paren {
            self.expect(Tok::RParen)?;
        }

        self.expect(Tok::Arrow)?;
        self.push_binder(binder.clone());
        let body = Rc::new(self.do_parse_expr()?);
        self.pop_binder();
        Ok(Node::lambda(binder, body, sloc))
    }

    /// Parse a let expression: `let x : T = v in e` or `let x = v in e`
    fn parse_let(&mut self) -> Result<Node, Error> {
        let sloc = self.sloc();
        self.expect(Tok::Let)?;

        let (binder_sloc, name) = self.expect_id_at("let binding name")?;
        let mut binder = VarDef::new(name, binder_sloc);

        // Optional type annotation comes before `=`
        if self.consume(Tok::Colon) {
            Rc::get_mut(&mut binder).unwrap().declared_type = Some(Rc::new(self.do_parse_expr()?));
        }

        self.expect(Tok::Assign)?;
        // The value is parsed before the binder is pushed, so it cannot see
        // the variable it defines.
        let value = Rc::new(self.do_parse_expr()?);
        Rc::get_mut(&mut binder).unwrap().value = Some(value.clone());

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

        Ok(Node::let_binding(binder, value, body, sloc))
    }

    /// Parse an assert expression: `assert : e : t` or `assert : a ≡ b`
    fn parse_assert(&mut self) -> Result<Node, Error> {
        let sloc = self.sloc();
        self.expect(Tok::Assert)?;
        self.expect(Tok::Colon)?;
        let expr = self.do_parse_expr()?;
        match expr.expr {
            Expr::Annot {
                expr: inner,
                type_annotation,
            } => Ok(Node::new(
                Expr::Assert {
                    expr: inner,
                    type_annotation,
                },
                sloc,
            )),
            Expr::TypeEquiv { left, right } => {
                Ok(Node::new(Expr::AssertEquiv { left, right }, sloc))
            }
            // `assert : T` asserts `T ≡ T`
            other => Ok(Node::new(
                Expr::AssertEquiv {
                    left: Rc::new(Node::new(other.clone(), sloc.clone())),
                    right: Rc::new(Node::new(other, sloc.clone())),
                },
                sloc,
            )),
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
                Ok(Rc::from("None"))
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
    fn parse_if(&mut self) -> Result<Node, Error> {
        let sloc = self.sloc();
        self.expect(Tok::If)?;
        let condition = self.do_parse_expr()?;
        self.expect(Tok::Then)?;
        let then_branch = self.do_parse_expr()?;
        self.expect(Tok::Else)?;
        let else_branch = self.do_parse_expr()?;
        Ok(Node::if_then_else(
            condition,
            then_branch,
            else_branch,
            sloc,
        ))
    }

    /// Parse a forall expression: `forall x : T -> U`
    fn parse_forall(&mut self) -> Result<Node, Error> {
        let sloc = self.sloc();
        self.expect(Tok::Forall)?;

        // Parse opening paren if present
        let has_paren = self.consume(Tok::LParen);

        let (param_sloc, param) = self.expect_id_at("forall parameter")?;
        let mut binder = VarDef::new(param, param_sloc);
        if self.consume(Tok::Colon) {
            // Inside parens arrows are unambiguous; without parens stop
            // below arrow precedence so the forall's own `->` survives
            let ty = if has_paren {
                self.do_parse_expr()?
            } else {
                self.parse_expr_type_ops()?
            };
            Rc::get_mut(&mut binder).unwrap().declared_type = Some(Rc::new(ty));
        }

        // Parse closing paren if we had opening
        if has_paren {
            self.expect(Tok::RParen)?;
        }

        self.expect(Tok::Arrow)?;

        self.push_binder(binder.clone());
        let body = self.do_parse_expr()?;
        self.pop_binder();
        Ok(Node::forall(binder, body, sloc))
    }

    /// Parse a list: `[1, 2, 3]` or `[] : List T`
    fn parse_list(&mut self, sloc: SLoc) -> Result<Node, Error> {
        if self.consume(Tok::RBracket) {
            // Empty list - check for type annotation
            if self.consume(Tok::Colon) {
                let ty = self.do_parse_expr()?;
                Ok(Node::new(Expr::EmptyList(Rc::new(ty)), sloc.clone()))
            } else {
                // Empty list without type - use unchecked
                let type_node = Node::new(Expr::TypeType, sloc.clone());
                Ok(Node::new(Expr::EmptyList(Rc::new(type_node)), sloc))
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
            Ok(Node::new(
                Expr::ListLiteral(elements.into_iter().map(Rc::new).collect()),
                sloc,
            ))
        }
    }

    /// Parse a record: `{ x = v, ... }` (literal), `{ x : T, ... }` (type),
    /// `{=}` (empty literal) or `{}` (empty type).
    ///
    /// The distinction is purely syntactic: `=` after a field name means a
    /// literal field, `:` means a type field. Mixing them is an error.
    fn parse_record_or_type(&mut self, sloc: SLoc) -> Result<Node, Error> {
        self.consume(Tok::Comma); // leading comma: `{ , x = 1 }` / `{ , = }`

        // `{=}` - empty record literal (optionally with commas: `{=,}` / `{ , =, }`)
        if self.consume(Tok::Assign) {
            self.consume(Tok::Comma);
            self.expect(Tok::RBrace)?;
            return Ok(Node::new(Expr::EmptyRecord, sloc));
        }

        // `{}` - empty record type
        if self.consume(Tok::RBrace) {
            return Ok(Node::new(Expr::RecordType(Vec::new()), sloc));
        }

        let mut fields: Vec<(Rc<str>, Rc<Node>)> = Vec::new();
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
                    Rc::new(Node::new(Expr::Var(var), sloc.clone())),
                ));
            }

            if !self.consume(Tok::Comma) {
                break;
            }
        }

        self.expect(Tok::RBrace)?;

        match is_type {
            Some(true) => Ok(Node::new(Expr::RecordType(fields), sloc)),
            _ => Ok(Node::new(Expr::Record(fields), sloc)),
        }
    }

    /// Parse a union type or union constructor:
    /// `<Con1 : T1 | Con2 | ...>`, optionally with leading/trailing `|`
    /// delimiters, bare alternatives (no `: T`), and empty `< >`.
    /// `<...>.Con` parses as field selection on the union type (the
    /// dhall-standard encoding); the payload is supplied by ordinary
    /// application of the constructor.
    fn parse_union(&mut self, sloc: SLoc) -> Result<Node, Error> {
        let mut variants: Vec<(Rc<str>, Option<Rc<Node>>)> = Vec::new();
        // `< A = v >` — a union LITERAL: exactly one alternative carries a
        // value with `=`
        let mut literal: Option<(Rc<str>, Rc<Node>)> = None;

        self.consume(Tok::VBar); // leading delimiter
                                 // Alternatives are parsed at parse_expr_concat level so the closing
                                 // `>` is not consumed as a comparison operator.
        while !matches!(self.current(), Some(Tok::Greater)) {
            let name = self.expect_label("union alternative name")?;
            if self.consume(Tok::Assign) {
                let value = Rc::new(self.parse_expr_concat()?);
                literal = Some((name.clone(), value));
                variants.push((name, None));
            } else if self.consume(Tok::Colon) {
                variants.push((name, Some(Rc::new(self.parse_expr_concat()?))));
            } else {
                variants.push((name, None)); // bare alternative
            }
            if !self.consume(Tok::VBar) {
                break;
            }
        }
        self.expect(Tok::Greater)?;

        if let Some((constructor, value)) = literal {
            return Ok(Node::new(
                Expr::UnionLiteral {
                    constructor,
                    value: Some(value),
                    union_type: Rc::new(Node::new(Expr::UnionType(variants), sloc.clone())),
                },
                sloc,
            ));
        }

        let union_type = Node::new(Expr::UnionType(variants), sloc.clone());

        // `<...>.Con` — field access on the union type yields the constructor
        if self.consume(Tok::Dot) {
            let constructor = self.expect_label("union constructor")?;
            Ok(Node::new(
                Expr::FieldAccess {
                    record: Rc::new(union_type),
                    field: constructor,
                },
                sloc,
            ))
        } else {
            Ok(union_type)
        }
    }
}

/// Render `name = value` in dotted form (`name.a.b = v`) when `value` is a
/// nested single-field record chain.
fn dotted_field(name: &Rc<str>, value: &Node) -> String {
    let mut prefix = (*name).to_string();
    let mut cur = value;
    loop {
        match &cur.expr {
            Expr::Record(fields) if fields.len() == 1 => {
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
fn nest_dotted(path: &[Rc<str>], value: Node, sloc: &SLoc, is_type: bool) -> Node {
    let mut node = value;
    for label in path.iter().rev() {
        let fields = vec![(label.clone(), Rc::new(node))];
        node = if is_type {
            Node::new(Expr::RecordType(fields), sloc.clone())
        } else {
            Node::record(fields, sloc.clone())
        };
    }
    node
}

impl Parser {
    /// Parse a Dhall expression from a token stream (for testing)
    pub fn parse_expr_from_tokens(tokens: Vec<(SLoc, Tok)>) -> Result<Node, Error> {
        let mut parser = Parser::from_tokens(tokens);
        parser.do_parse_file()
    }

    /// Parse a Dhall expression from a source string
    pub fn parse_source(source: &str) -> Result<Node, Error> {
        Self::parse_with_label("<source>", source)
    }

    /// Parse a Dhall expression from a string, reporting errors against `label`
    /// (a file path under std, any label in nostd)
    pub fn parse_with_label(label: &str, source: &str) -> Result<Node, Error> {
        let buf = source.as_bytes().to_vec();
        let lexer = Lexer::new(label, buf);
        let mut parser = Parser::from_lexer(lexer);
        parser.do_parse_file()
    }

    /// Parse a Dhall expression from a source string, using `ctx`'s builtins
    /// for slashed-identifier lexing (custom builtins with `/` in their name)
    pub fn parse_source_with_ctx(source: &str, ctx: &crate::Context) -> Result<Node, Error> {
        Self::parse_with_label_ctx("<source>", source, ctx)
    }

    /// Like [`Parser::parse_with_label`], but lexes with the builtin modules
    /// of `ctx` instead of just the standard ones
    pub fn parse_with_label_ctx(
        label: &str,
        source: &str,
        ctx: &crate::Context,
    ) -> Result<Node, Error> {
        let buf = source.as_bytes().to_vec();
        let lexer = Lexer::new(label, buf).with_context(ctx);
        let mut parser = Parser::from_lexer(lexer);
        parser.do_parse_file()
    }

    /// Parse a Dhall expression from a token stream (convenience method)
    pub fn parse_expr(tokens: Vec<(SLoc, Tok)>) -> Result<Node, Error> {
        Parser::parse_expr_from_tokens(tokens)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_type_interning() {
        let ctx = crate::Context::new();
        let sloc = SLoc::unknown();
        let ty1 = ctx.intern_type(Rc::new(Node::new(Expr::NaturalType, sloc.clone())));
        let ty2 = ctx.intern_type(Rc::new(Node::new(Expr::NaturalType, sloc)));

        // Same type should return same Rc
        assert!(Rc::ptr_eq(&ty1, &ty2));
    }

    #[test]
    fn test_node_creation() {
        let sloc = SLoc::unknown();
        let node = Node::natural(42, sloc.clone());

        assert!(matches!(node.expr, Expr::Natural(42)));
        assert_eq!(node.sloc.file, sloc.file);
    }

    #[test]
    fn test_lambda_node() {
        let sloc = SLoc::unknown();
        let binder = VarDef::new(Rc::from("x"), sloc.clone());
        let body = Rc::new(Node::var(Rc::from("x"), sloc.clone()));
        let lambda = Node::lambda(binder.clone(), body.clone(), sloc.clone());

        match &lambda.expr {
            Expr::Lambda { binder: b, .. } => assert_eq!(b.name.as_ref(), "x"),
            _ => panic!("Expected Lambda"),
        }

        // Body should be shared (Rc)
        let lambda2 = Node::lambda(binder, body.clone(), sloc);
        assert!(Rc::ptr_eq(lambda.expr.body(), lambda2.expr.body()));
    }

    // Helper for pattern matching in tests
    impl Expr {
        fn body(&self) -> &Rc<Node> {
            match self {
                Expr::Lambda { body, .. } => body,
                _ => panic!("Not a lambda"),
            }
        }
    }

    fn lex_and_parse(source: &str) -> Result<Node, Error> {
        use crate::lex::Lexer;

        let buf = source.as_bytes().to_vec();
        let lexer = Lexer::new("test.dhall", buf);

        let mut parser = Parser::from_lexer(lexer);
        parser.do_parse_expr()
    }

    #[test]
    fn test_parse_natural() {
        let node = lex_and_parse("42").unwrap();
        assert!(matches!(node.expr, Expr::Natural(42)));
        assert_eq!(format!("{}", node), "42");
    }

    #[test]
    fn test_parse_negative_integer() {
        let node = lex_and_parse("-5").unwrap();
        assert!(matches!(node.expr, Expr::Integer(-5)));
        assert_eq!(format!("{}", node), "-5");
    }

    #[test]
    fn test_parse_double() {
        let node = lex_and_parse("3.14").unwrap();
        let expected: f64 = "3.14".parse().unwrap();
        assert!(matches!(node.expr, Expr::Double(n) if (n - expected).abs() < 0.001));
        assert_eq!(format!("{}", node), "3.14");
    }

    #[test]
    fn test_parse_bool() {
        let node = lex_and_parse("True").unwrap();
        assert!(matches!(node.expr, Expr::Bool(true)));
        assert_eq!(format!("{}", node), "True");

        let node = lex_and_parse("False").unwrap();
        assert!(matches!(node.expr, Expr::Bool(false)));
        assert_eq!(format!("{}", node), "False");
    }

    #[test]
    fn test_parse_string() {
        let node = lex_and_parse("\"hello\"").unwrap();
        match &node.expr {
            Expr::Text(s) => assert_eq!(s.as_ref(), "hello"),
            _ => panic!("Expected Text"),
        }
        assert_eq!(format!("{}", node), "\"hello\"");
    }

    #[test]
    fn test_parse_variable() {
        let node = lex_and_parse("x").unwrap();
        match &node.expr {
            Expr::Var(var) => {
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
        match &node.expr {
            Expr::App { func, arg } => {
                match &func.expr {
                    Expr::Var(f) => assert_eq!(f.name.as_ref(), "f"),
                    _ => panic!("Expected Var"),
                }
                match &arg.expr {
                    Expr::Var(x) => assert_eq!(x.name.as_ref(), "x"),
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
        match &node.expr {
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
        match &node.expr {
            Expr::Lambda { binder, .. } => {
                assert_eq!(binder.name.as_ref(), "x");
                assert!(binder.declared_type.is_some());
            }
            _ => panic!("Expected Lambda with type"),
        }
        let output = format!("{}", node);
        assert!(output.contains("x :") && output.contains("->"));
    }

    #[test]
    fn test_parse_ascii_lambda_simple() {
        let node = lex_and_parse("\\x -> x").unwrap();
        match &node.expr {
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
        match &node.expr {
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
        match &node.expr {
            Expr::Lambda { binder, .. } => {
                assert_eq!(binder.name.as_ref(), "x");
                assert!(binder.declared_type.is_some());
            }
            _ => panic!("Expected Lambda with type"),
        }
        let output = format!("{}", node);
        assert!(output.contains("x :") && output.contains("->"));
    }

    #[test]
    fn test_parse_union_type() {
        let node = lex_and_parse("<Left : Natural | Right : Text>").unwrap();
        match &node.expr {
            Expr::UnionType(variants) => {
                assert_eq!(variants.len(), 2);
                assert_eq!(variants[0].0.as_ref(), "Left");
                assert_eq!(variants[1].0.as_ref(), "Right");
            }
            _ => panic!("Expected UnionType, got: {:?}", node.expr),
        }
        let output = format!("{}", node);
        assert!(output.contains("Left") && output.contains("Right") && output.contains("|"));
    }

    #[test]
    fn test_parse_union_literal() {
        // `.Ctor` is field access on the union type; the payload is applied
        let node = lex_and_parse("<Left : Natural | Right : Text>.Left 42").unwrap();
        match &node.expr {
            Expr::App { func, arg } => {
                match &func.expr {
                    Expr::FieldAccess { record, field } => {
                        assert_eq!(field.as_ref(), "Left");
                        assert!(matches!(record.expr, Expr::UnionType(_)));
                    }
                    _ => panic!("Expected FieldAccess, got: {:?}", func.expr),
                }
                assert!(matches!(arg.expr, Expr::Natural(42)));
            }
            _ => panic!("Expected App, got: {:?}", node.expr),
        }
        let output = format!("{}", node);
        assert!(output.contains("Left") && output.contains("42"));
    }

    #[test]
    fn test_parse_union_bare_and_delims() {
        // bare alternatives, leading/trailing delimiters, empty union
        let node = lex_and_parse("< | x | y : Natural | >").unwrap();
        match &node.expr {
            Expr::UnionType(variants) => {
                assert_eq!(variants.len(), 2);
                assert!(variants[0].1.is_none(), "x should be bare");
                assert!(variants[1].1.is_some(), "y should have a payload");
            }
            _ => panic!("Expected UnionType, got: {:?}", node.expr),
        }
        assert!(matches!(
            lex_and_parse("< >").unwrap().expr,
            Expr::UnionType(ref v) if v.is_empty()
        ));
        assert!(matches!(
            lex_and_parse("< | >").unwrap().expr,
            Expr::UnionType(ref v) if v.is_empty()
        ));
        // bare union literal: `< a >.a` is field access, no application
        let node = lex_and_parse("< a >.a").unwrap();
        assert!(matches!(
            node.expr,
            Expr::FieldAccess { ref field, .. } if field.as_ref() == "a"
        ));
    }

    #[test]
    fn test_parse_interpolation() {
        let node = lex_and_parse("\"hello ${name}!\"").unwrap();
        match &node.expr {
            Expr::InterpolatedText(parts) => {
                assert_eq!(parts.len(), 3);
                assert!(matches!(&parts[0], InterpolationPart::Text(t) if t.as_ref() == "hello "));
                assert!(matches!(&parts[1], InterpolationPart::Expr(_)));
                assert!(matches!(&parts[2], InterpolationPart::Text(t) if t.as_ref() == "!"));
            }
            _ => panic!("Expected InterpolatedText, got: {:?}", node.expr),
        }
        // plain string still parses as Text
        assert!(matches!(
            lex_and_parse("\"plain\"").unwrap().expr,
            Expr::Text(_)
        ));
        // interpolation at the very start (no leading chunk)
        let node = lex_and_parse("\"${x}\"").unwrap();
        assert!(matches!(node.expr, Expr::InterpolatedText(_)));
    }

    #[test]
    fn test_parse_let() {
        let node = lex_and_parse("let x = 1 in x").unwrap();
        match &node.expr {
            Expr::Let { binder, .. } => {
                assert_eq!(binder.name.as_ref(), "x");
            }
            _ => panic!("Expected Let"),
        }
        let output = format!("{}", node);
        assert!(output.contains("let x = 1 in x"));
    }

    #[test]
    fn test_parse_if() {
        let node = lex_and_parse("if True then 1 else 2").unwrap();
        assert!(matches!(node.expr, Expr::If { .. }));
        assert_eq!(format!("{}", node), "if True then 1 else 2");
    }

    #[test]
    fn test_parse_parentheses() {
        let node = lex_and_parse("(42)").unwrap();
        assert!(matches!(node.expr, Expr::Natural(42)));
        assert_eq!(format!("{}", node), "42");
    }

    #[test]
    fn test_parse_arithmetic() {
        let node = lex_and_parse("1 + 2 * 3").unwrap();
        // Multiplication has higher precedence
        match &node.expr {
            Expr::Add(left, right) => {
                assert!(matches!(left.expr, Expr::Natural(1)));
                assert!(matches!(right.expr, Expr::Multiply(..)));
            }
            _ => panic!("Expected Add"),
        }
        assert_eq!(format!("{}", node), "1 + 2 * 3");
    }

    #[test]
    fn test_parse_record() {
        let node = lex_and_parse("{ x = 1, y = 2 }").unwrap();
        match &node.expr {
            Expr::Record(ref fields) => assert_eq!(fields.len(), 2),
            _ => panic!("Expected Record"),
        }
        let output = format!("{}", node);
        assert!(output.contains("x = 1") && output.contains("y = 2"));
    }

    #[test]
    fn test_parse_field_access() {
        let node = lex_and_parse("r.x").unwrap();
        match &node.expr {
            Expr::FieldAccess { record, field } => {
                match &record.expr {
                    Expr::Var(var) => assert_eq!(var.name.as_ref(), "r"),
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
        match &node.expr {
            Expr::ListLiteral(ref elements) => assert_eq!(elements.len(), 3),
            _ => panic!("Expected ListLiteral"),
        }
        assert_eq!(format!("{}", node), "[1, 2, 3]");
    }

    #[test]
    fn test_parse_combine() {
        let node = lex_and_parse("a ∧ b").unwrap();
        match &node.expr {
            Expr::Combine { .. } => {}
            _ => panic!("Expected Combine"),
        }
        assert_eq!(format!("{}", node), "a ∧ b");
    }

    #[test]
    fn test_parse_annot() {
        // x : Natural
        let node = lex_and_parse("x : Natural").unwrap();
        match &node.expr {
            Expr::Annot { .. } => {}
            _ => panic!("Expected Annot"),
        }
        // Check Display
        let output = format!("{}", node);
        assert!(output.contains(":") && output.contains("Natural"));
    }

    #[test]
    fn test_parse_forall() {
        let node = lex_and_parse("∀(x : Natural) -> x").unwrap();
        match &node.expr {
            Expr::Forall { .. } => {}
            _ => panic!("Expected Forall"),
        }
        let output = format!("{}", node);
        assert!(output.contains("forall") && output.contains("->"));
    }

    #[test]
    fn test_parse_complex() {
        // Test a more complex expression
        let node = lex_and_parse("λx -> let y = x + 1 in y * 2").unwrap();
        match &node.expr {
            Expr::Lambda { .. } => {}
            _ => panic!("Expected Lambda"),
        }
        let output = format!("{}", node);
        assert!(output.contains("\\x ->") && output.contains("let y = x + 1 in y * 2"));
    }

    #[test]
    fn test_var_def_linking() {
        let node = lex_and_parse("λ(x : Natural) -> x").unwrap();
        match &node.expr {
            Expr::Lambda { binder, body } => {
                match &body.expr {
                    Expr::Var(var) => {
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
        match &node.expr {
            Expr::Lambda {
                binder: outer,
                body,
            } => match &body.expr {
                Expr::Lambda {
                    binder: inner,
                    body,
                } => match &body.expr {
                    Expr::Var(var) => {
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
        match &node.expr {
            Expr::Let { binder, value, .. } => {
                match &binder.value {
                    Some(v) => assert!(Rc::ptr_eq(v, value)),
                    None => panic!("Binder should share the let value"),
                }
                match &node.expr {
                    Expr::Let { body, .. } => match &body.expr {
                        Expr::Var(var) => {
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
        match &node.expr {
            Expr::OptionalSome(v) => match &v.expr {
                Expr::Natural(1) => {}
                _ => panic!("Expected Natural(1)"),
            },
            _ => panic!("Expected OptionalSome, got: {:?}", node.expr),
        }
        assert_eq!(format!("{}", node), "Some 1");
    }

    #[test]
    fn test_parse_none() {
        // None applied to a type
        let node = lex_and_parse("None Natural").unwrap();
        assert!(matches!(&node.expr, Expr::OptionalNone(_)));

        // Bare None: kept as a builtin constant for the type checker
        let node = lex_and_parse("None").unwrap();
        match &node.expr {
            Expr::Builtin(name) => assert_eq!(name.as_ref(), "None"),
            _ => panic!("Expected Builtin(None), got: {:?}", node.expr),
        }
    }

    #[test]
    fn test_parse_merge_keyword() {
        let node = lex_and_parse("merge { Left = f } x : Natural").unwrap();
        match &node.expr {
            Expr::Merge {
                handlers: _,
                union: _,
                annot: Some(_),
            } => {}
            _ => panic!("Expected Merge with annotation, got: {:?}", node.expr),
        }
        let node = lex_and_parse("merge { Left = f } x").unwrap();
        match &node.expr {
            Expr::Merge { annot: None, .. } => {}
            _ => panic!("Expected Merge without annotation"),
        }
    }

    #[test]
    fn test_parse_assert() {
        let node = lex_and_parse("assert : 1 + 1 : Natural").unwrap();
        assert!(matches!(node.expr, Expr::Assert { .. }));

        let node = lex_and_parse("assert : 1 + 1 ≡ 2").unwrap();
        assert!(matches!(node.expr, Expr::AssertEquiv { .. }));
    }

    #[test]
    fn test_parse_tomap() {
        let node = lex_and_parse("toMap r").unwrap();
        match &node.expr {
            Expr::ToMap { annot: None, .. } => {}
            _ => panic!("Expected ToMap, got: {:?}", node.expr),
        }
        let node = lex_and_parse("toMap r : List Natural").unwrap();
        match &node.expr {
            Expr::ToMap { annot: Some(_), .. } => {}
            _ => panic!("Expected ToMap with annotation"),
        }
    }

    #[test]
    fn test_parse_with() {
        let node = lex_and_parse("r with x = 1").unwrap();
        match &node.expr {
            Expr::FieldModification { path, .. } => {
                assert_eq!(path.len(), 1);
                assert_eq!(path[0], PathComponent::Label(Rc::from("x")));
            }
            _ => panic!("Expected FieldModification, got: {:?}", node.expr),
        }
        // dotted path and chained with stay left-associative
        let node = lex_and_parse("r with a.b = 1 with c = 2").unwrap();
        match &node.expr {
            Expr::FieldModification { path, record, .. } => {
                assert_eq!(path.len(), 1);
                assert!(
                    matches!(&record.expr, Expr::FieldModification { path, .. } if path.len() == 2)
                );
            }
            _ => panic!("Expected chained FieldModification, got: {:?}", node.expr),
        }
    }

    #[test]
    fn test_arrow_type_sugar() {
        // `Natural -> Natural` desugars to an anonymous forall
        let node = lex_and_parse("Natural -> Natural").unwrap();
        match &node.expr {
            Expr::Forall { binder, body } => {
                assert_eq!(binder.name.as_ref(), "_");
                assert!(binder.declared_type.is_some());
                assert!(matches!(body.expr, Expr::Var(_)));
            }
            _ => panic!("Expected Forall from arrow sugar, got: {:?}", node.expr),
        }

        // Right-associative: Natural -> Natural -> Natural = Natural -> (Natural -> Natural)
        let node = lex_and_parse("Natural -> Natural -> Natural").unwrap();
        match &node.expr {
            Expr::Forall { body, .. } => {
                assert!(matches!(body.expr, Expr::Forall { .. }));
            }
            _ => panic!("Expected right-nested Forall"),
        }
    }

    #[test]
    fn test_forall_ascii_keyword() {
        let node = lex_and_parse("forall(x : Natural) -> x").unwrap();
        match &node.expr {
            Expr::Forall { binder, .. } => {
                assert_eq!(binder.name.as_ref(), "x");
                assert!(binder.declared_type.is_some());
            }
            _ => panic!("Expected Forall, got: {:?}", node.expr),
        }
    }
}
