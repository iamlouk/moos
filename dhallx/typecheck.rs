//! Type synthesis (annotations make unification unnecessary). Equality is
//! judgmental: normalize both sides, compare up to alpha. `Type : Kind : Sort`.

use alloc::rc::Rc;
use alloc::vec::Vec;

#[cfg(not(feature = "std"))]
use alloc::string::{String, ToString};

#[cfg(not(feature = "std"))]
use alloc::format;
#[cfg(not(feature = "std"))]
use alloc::vec;

use hashbrown::{HashMap, HashSet};

use crate::ast::{Expr, Var, VarDef};
use crate::eval::{alpha_eq, normalize, shift, subst};
use crate::Context;
use crate::{Error, SLoc};

/// Universe ranks for `cmax`: `Type` < `Kind` < `Sort`
const RANK_TYPE: u8 = 0;
const RANK_KIND: u8 = 1;
const RANK_SORT: u8 = 2;

/// Builtin / alternative names referenced in several rules below
const BUILTIN_NONE: &str = "None";
const BUILTIN_SOME: &str = "Some";
const SHOW_CONSTRUCTOR: &str = "showConstructor";
/// The superset `Any` top type (dhallx extension)
pub(crate) const BUILTIN_ANY: &str = "Any";
/// Field names of the `toMap` result entry type
const MAP_KEY_FIELD: &str = "mapKey";
const MAP_VALUE_FIELD: &str = "mapValue";
/// Field names of a date-time literal's record type (shared with `eval`)
const FIELD_DATE: &str = "date";
const FIELD_TIME: &str = "time";
const FIELD_TIMEZONE: &str = "timeZone";
/// Length of the `YYYY-MM-DD` prefix of a date-time literal
const DATE_PREFIX_LEN: usize = 10;

// Location-free type constructors. Types are location-free by design: no
// error path reads a type's sloc, so every type node the checker builds
// carries `SLoc::unknown()`.

fn ty_nat() -> Expr {
    Expr::NaturalType {
        sloc: SLoc::unknown(),
    }
}

fn ty_int() -> Expr {
    Expr::IntegerType {
        sloc: SLoc::unknown(),
    }
}

fn ty_double() -> Expr {
    Expr::DoubleType {
        sloc: SLoc::unknown(),
    }
}

fn ty_bool() -> Expr {
    Expr::BoolType {
        sloc: SLoc::unknown(),
    }
}

fn ty_text() -> Expr {
    Expr::TextType {
        sloc: SLoc::unknown(),
    }
}

fn ty_bytes() -> Expr {
    Expr::BytesType {
        sloc: SLoc::unknown(),
    }
}

fn ty_time() -> Expr {
    Expr::TimeType {
        sloc: SLoc::unknown(),
    }
}

fn ty_date() -> Expr {
    Expr::DateType {
        sloc: SLoc::unknown(),
    }
}

fn ty_timezone() -> Expr {
    Expr::TimeZoneType {
        sloc: SLoc::unknown(),
    }
}

fn ty_type() -> Expr {
    Expr::TypeType {
        sloc: SLoc::unknown(),
    }
}

fn ty_kind() -> Expr {
    Expr::KindType {
        sloc: SLoc::unknown(),
    }
}

fn ty_sort() -> Expr {
    Expr::SortType {
        sloc: SLoc::unknown(),
    }
}

fn ty_record(fields: Vec<(Rc<str>, Rc<Expr>)>) -> Expr {
    Expr::RecordType {
        fields,
        sloc: SLoc::unknown(),
    }
}

fn ty_union(alts: Vec<(Rc<str>, Option<Rc<Expr>>)>) -> Expr {
    Expr::UnionType {
        alts,
        sloc: SLoc::unknown(),
    }
}

fn ty_list(elem: Rc<Expr>) -> Expr {
    Expr::ListType {
        elem_type: elem,
        sloc: SLoc::unknown(),
    }
}

fn ty_optional(elem: Rc<Expr>) -> Expr {
    Expr::OptionalType {
        elem_type: elem,
        sloc: SLoc::unknown(),
    }
}

fn ty_forall(binder: Rc<VarDef>, body: Rc<Expr>) -> Expr {
    Expr::Forall {
        binder,
        body,
        sloc: SLoc::unknown(),
    }
}

fn ty_equiv(left: Rc<Expr>, right: Rc<Expr>) -> Expr {
    Expr::TypeEquiv {
        left,
        right,
        sloc: SLoc::unknown(),
    }
}

/// `List T` / `Optional T` in the normalizer's normal form
fn list_of(elem: &Expr) -> Rc<Expr> {
    Rc::new(ty_list(Rc::new(elem.clone())))
}

fn optional_of(elem: &Expr) -> Rc<Expr> {
    Rc::new(ty_optional(Rc::new(elem.clone())))
}

/// Max of two universes (Type < Kind < Sort)
fn cmax(a: &Expr, b: &Expr) -> Expr {
    fn rank(e: &Expr) -> u8 {
        match e {
            Expr::TypeType { .. } => RANK_TYPE,
            Expr::KindType { .. } => RANK_KIND,
            Expr::SortType { .. } => RANK_SORT,
            other => unreachable!("cmax on non-universe: {:?}", other),
        }
    }
    if rank(a) >= rank(b) {
        a.clone()
    } else {
        b.clone()
    }
}

/// Memoized alias resolutions, keyed by binder identity: the key holds the
/// binder alive (a bare address could be reused by a later binder and hand
/// back the wrong alias), the value caches `Var` -> def.value.
type AliasCache = core::cell::RefCell<HashMap<usize, (Rc<VarDef>, Rc<Expr>)>>;

pub struct TypeChecker<'a> {
    ctx: &'a Context,
    /// Memoized alias resolutions, so resolving `Var` -> def.value is O(1)
    /// after the first time.
    alias_cache: AliasCache,
    /// Normalized builtin signatures, keyed by builtin name: a signature is a
    /// constant, so it is normalized once per check rather than once per
    /// occurrence of the builtin.
    builtin_cache: core::cell::RefCell<HashMap<String, Rc<Expr>>>,
    /// Binders currently in scope, outermost first. A binder's stored type is
    /// written in the binder's own scope, so `infer_var` needs this to shift
    /// it into the use site's scope.
    stack: core::cell::RefCell<Vec<Rc<VarDef>>>,
    /// How many binders in `stack` carry each name. `len() == stack.len()`
    /// means every name is distinct, so no index can need shifting and
    /// `shift_into_scope` is a no-op.
    name_counts: core::cell::RefCell<HashMap<Rc<str>, u32>>,
}

impl<'a> TypeChecker<'a> {
    pub fn new(ctx: &'a Context) -> Self {
        Self {
            ctx,
            alias_cache: core::cell::RefCell::new(HashMap::new()),
            builtin_cache: core::cell::RefCell::new(HashMap::new()),
            stack: core::cell::RefCell::new(Vec::new()),
            name_counts: core::cell::RefCell::new(HashMap::new()),
        }
    }

    /// Type check a node, returning its (pooled) type.
    pub fn check(&self, node: &Expr) -> Result<Rc<Expr>, Error> {
        let ty = self.infer(node)?;
        Ok(self.ctx.intern_type(ty))
    }

    /// Infer the type of a node, as a normalized type expression.
    pub fn infer(&self, node: &Expr) -> Result<Rc<Expr>, Error> {
        let sloc = node.sloc().clone();
        match &node {
            // --- Literals ---
            Expr::Natural { .. } => Ok(Rc::new(ty_nat())),
            Expr::Integer { .. } => Ok(Rc::new(ty_int())),
            Expr::Double { .. } => Ok(Rc::new(ty_double())),
            Expr::Bool { .. } => Ok(Rc::new(ty_bool())),
            Expr::Text { .. } => Ok(Rc::new(ty_text())),
            Expr::Bytes { .. } => Ok(Rc::new(ty_bytes())),
            // defensive: unreachable today — the parser never produces Map
            // values (only `Map/*` builtins during normalization)
            Expr::Map { .. } => Err(Error::TypeError(
                sloc.clone(),
                "internal: Map value reached the typechecker".to_string(),
            )),
            Expr::TimeLit { .. } => Ok(Rc::new(ty_time())),
            Expr::DateLit { .. } => Ok(Rc::new(ty_date())),
            Expr::TimeZoneLit { .. } => Ok(Rc::new(ty_timezone())),
            Expr::DateTimeLit { value: raw, .. } => {
                // a date-time literal's type is the record type of its parts.
                // TODO: `eval::datetime_record` owns this split; share it once
                // it is `pub(crate)` instead of scanning the raw text twice.
                let has_tz = raw
                    .char_indices()
                    .skip(DATE_PREFIX_LEN)
                    .any(|(_, c)| c == '+' || c == '-');
                let mut fields: Vec<(Rc<str>, Rc<Expr>)> = vec![
                    (Rc::from(FIELD_DATE), Rc::new(ty_date())),
                    (Rc::from(FIELD_TIME), Rc::new(ty_time())),
                ];
                if has_tz {
                    fields.push((Rc::from(FIELD_TIMEZONE), Rc::new(ty_timezone())));
                }
                Ok(Rc::new(ty_record(fields)))
            }

            // --- Universes ---
            Expr::NaturalType { .. }
            | Expr::IntegerType { .. }
            | Expr::DoubleType { .. }
            | Expr::BoolType { .. }
            | Expr::TextType { .. }
            | Expr::BytesType { .. }
            | Expr::TimeType { .. }
            | Expr::DateType { .. }
            | Expr::TimeZoneType { .. } => Ok(Rc::new(ty_type())),
            Expr::TypeType { .. } => Ok(Rc::new(ty_kind())),
            Expr::KindType { .. } => Ok(Rc::new(ty_sort())),
            Expr::SortType { .. } => {
                Err(Error::TypeError(sloc, "Sort is not typeable".to_string()))
            }

            // --- Variables ---
            Expr::Var { var: v, .. } => self.infer_var(v, &sloc),

            // --- Builtins ---
            Expr::Builtin { name, .. } => self.builtin_type(name, &sloc),

            // --- Lambda ---
            Expr::Lambda { binder, body, .. } => {
                let annot = binder
                    .declared_type
                    .as_ref()
                    .ok_or_else(|| missing_annotation("lambda", &sloc))?;
                self.check_is_type(annot)?;
                let annot_n = self.resolve(annot);
                *binder.ty.borrow_mut() = Some(annot_n.clone());
                self.push_binder(binder);
                let body_ty = self.infer(body);
                self.pop_binder();
                let body_ty = body_ty?;
                let binder2 = Rc::new(VarDef {
                    name: binder.name.clone(),
                    sloc: binder.sloc.clone(),
                    declared_type: Some(annot_n),
                    value: None,
                    ty: core::cell::RefCell::new(None),
                });
                Ok(Rc::new(ty_forall(binder2, body_ty)))
            }

            // --- Application ---
            // Walk the application spine iteratively (like eval's normalize):
            // recursing per App node makes stack depth proportional to spine
            // length, which overflows on long builtin chains in debug builds
            Expr::App { .. } => {
                let mut args: Vec<&Expr> = Vec::new();
                let mut head = node;
                while let Expr::App { func, arg, .. } = &head {
                    args.push(arg.as_ref());
                    head = func;
                }
                args.reverse();
                let mut func_ty = self.infer(head)?;
                // HACK: `showConstructor e` has type `Text` when `e` is a
                // union or Optional value. The declared signature `Text -> Text`
                // cannot express that, so the last argument is checked by a
                // name-based rule instead of the forall below. Every earlier
                // argument still goes through the ordinary spine loop.
                let last = if is_show_constructor(head) {
                    args.pop()
                } else {
                    None
                };
                for arg in args {
                    let func_ty_n = normalize(self.ctx, &func_ty);
                    match &*func_ty_n {
                        Expr::Forall { binder, body, .. } => {
                            let dom = binder
                                .declared_type
                                .as_ref()
                                .ok_or_else(|| missing_annotation("forall", &sloc))?;
                            let arg_ty = self.infer(arg)?;
                            if !self.is_subtype(&arg_ty, dom) {
                                return Err(Error::TypeError(
                                    arg.sloc().clone(),
                                    format!("type mismatch: expected {}, found {}", dom, arg_ty),
                                ));
                            }
                            func_ty = crate::eval::relink_owned(subst(body, &binder.name, arg));
                        }
                        other => {
                            return Err(Error::TypeError(
                                head.sloc().clone(),
                                format!("cannot apply non-function of type {}", other),
                            ))
                        }
                    }
                }
                match last {
                    Some(arg) => match &*self.resolve(&self.infer(arg)?) {
                        Expr::UnionType { .. } | Expr::OptionalType { .. } => {
                            Ok(Rc::new(ty_text()))
                        }
                        other => Err(Error::TypeError(
                            arg.sloc().clone(),
                            format!(
                                "{} expects a union or Optional, found {}",
                                SHOW_CONSTRUCTOR, other
                            ),
                        )),
                    },
                    None => Ok(func_ty),
                }
            }

            // --- Let ---
            Expr::Let {
                binder,
                value,
                body,
                ..
            } => {
                let value_ty = self.infer(value)?;
                if let Some(annot) = &binder.declared_type {
                    self.check_is_type(annot)?;
                    if !self.is_subtype(&value_ty, annot) {
                        let (detail, at) = self.mismatch_detail(&value_ty, annot, &binder.sloc);
                        return Err(Error::TypeError(
                            at,
                            format!("let value does not match annotation: {}", detail),
                        ));
                    }
                }
                *binder.ty.borrow_mut() = Some(value_ty.clone());
                self.push_binder(binder);
                // Lets are transparent: infer the body in place. Var.def
                // pointers (fixed by the relink in `typecheck`) resolve to this
                // binder, whose ty we just cached — substituting the value into
                // the body instead would make every later pass re-walk all
                // occurrences and blow up quadratically in let depth.
                // No normalize before infer: evaluating first would collapse
                // e.g. record projections and lose the selector's type.
                let body_ty = self.infer(body);
                self.pop_binder();
                body_ty
            }

            // --- If ---
            Expr::If {
                condition,
                then_branch,
                else_branch,
                ..
            } => {
                let cond_ty = self.infer(condition)?;
                let cond_ty = normalize(self.ctx, &cond_ty);
                if !matches!(&*cond_ty, Expr::BoolType { .. }) {
                    return Err(Error::TypeError(
                        condition.sloc().clone(),
                        format!("if condition must be Bool, found {}", cond_ty),
                    ));
                }
                let then_ty = self.infer(then_branch)?;
                let else_ty = self.infer(else_branch)?;
                if !self.eq_types(&then_ty, &else_ty) {
                    return Err(Error::TypeError(
                        else_branch.sloc().clone(),
                        format!(
                            "if branches have different types: {} vs {}",
                            then_ty, else_ty
                        ),
                    ));
                }
                Ok(then_ty)
            }

            // --- Annotation ---
            Expr::Annot {
                expr,
                type_annotation,
                ..
            } => {
                // `Sort` is a valid annotation only for `Kind` (e.g. `Kind : Sort`)
                if matches!(&*self.resolve(type_annotation), Expr::SortType { .. }) {
                    // only `Kind` has type `Sort`
                    let expr_ty = self.infer(expr)?;
                    if !matches!(&*self.resolve(&expr_ty), Expr::SortType { .. }) {
                        return Err(Error::TypeError(
                            sloc,
                            "only `Kind` can be annotated with `Sort`".to_string(),
                        ));
                    }
                    return Ok(Rc::new(ty_sort()));
                }
                self.check_is_type(type_annotation)?;
                let expr_ty = self.infer(expr)?;
                if !self.is_subtype(&expr_ty, type_annotation) {
                    let (detail, at) = self.mismatch_detail(&expr_ty, type_annotation, &sloc);
                    return Err(Error::TypeError(
                        at,
                        format!("annotation mismatch: {}", detail),
                    ));
                }
                // resolve let-aliases so `1 : T` has type `Natural`, not `T`
                Ok(self.resolve(type_annotation))
            }

            // --- Forall ---
            Expr::Forall { binder, body, .. } => {
                let annot = binder
                    .declared_type
                    .as_ref()
                    .ok_or_else(|| missing_annotation("forall", &sloc))?;
                // validate the domain is a type (its universe is not part of
                // the forall's kind, per the standard's kinding rule)
                self.universe_of(annot)?;
                // resolve let-aliases first, like the Lambda arm: `let A = Type
                // in forall (x : A) -> x` has domain `Type`, not the alias `A`
                let annot_n = self.resolve(annot);
                *binder.ty.borrow_mut() = Some(annot_n);
                self.push_binder(binder);
                let cod_universe = self.universe_of(body);
                self.pop_binder();
                let cod_universe = cod_universe?;
                // Standard kinding: a forall has kind Type if its codomain
                // has kind Type, Kind if the codomain has kind Kind, else Sort
                // (the domain's universe does not participate)
                let kind = match &cod_universe {
                    Expr::TypeType { .. } => ty_type(),
                    Expr::KindType { .. } => ty_kind(),
                    _ => ty_sort(),
                };
                Ok(Rc::new(kind))
            }

            // --- Records ---
            Expr::Record { fields, .. } => {
                let mut out: Vec<(Rc<str>, Rc<Expr>)> = Vec::with_capacity(fields.len());
                // field name -> index in `out`, so a duplicate is O(1) to find
                let mut index: HashMap<Rc<str>, usize> = HashMap::with_capacity(fields.len());
                for (name, value) in fields {
                    let vt = self.infer(value)?;
                    match index.get(name.as_ref()) {
                        // Duplicate key (e.g. from dotted fields): the standard
                        // desugars `{ x = a, x = b }` to `{ x = a ∧ b }`, so the
                        // two field types have to combine as record types — `∧`
                        // rejects non-records and colliding fields
                        Some(&i) => {
                            let prev = &out[i].1;
                            let combined = combine_record_types(
                                &normalize(self.ctx, prev),
                                &normalize(self.ctx, &vt),
                            )
                            .ok_or_else(|| {
                                Error::TypeError(
                                    sloc.clone(),
                                    format!(
                                        "duplicate field `{}` does not combine: {} ∧ {}",
                                        name, prev, vt
                                    ),
                                )
                            })?;
                            out[i].1 = Rc::new(ty_record(combined));
                        }
                        None => {
                            index.insert(name.clone(), out.len());
                            out.push((name.clone(), vt));
                        }
                    }
                }
                Ok(Rc::new(ty_record(out)))
            }
            Expr::EmptyRecord { .. } => Ok(Rc::new(ty_record(Vec::new()))),
            Expr::RecordType { fields, .. } => {
                // "If a record type has duplicate fields then it is a type error."
                if let Some(dup) = first_duplicate(fields.iter().map(|(k, _)| k)) {
                    return Err(Error::TypeError(
                        sloc.clone(),
                        format!("record type has duplicate field `{}`", dup),
                    ));
                }
                let kind = self.kind_of_record_fields(fields)?;
                Ok(Rc::new(kind))
            }

            // --- Lists / Optionals (the normalizer's normal form for
            // `List T` / `Optional T`; the source form is an application of
            // the `List`/`Optional` builtin and is handled by the App arm) ---
            Expr::ListType { elem_type: ty, .. } | Expr::OptionalType { elem_type: ty, .. } => {
                let kind = self.universe_of(ty)?;
                Ok(Rc::new(kind))
            }

            // --- Unions ---
            Expr::UnionType { alts: variants, .. } => {
                // "If two alternatives share the same name then that is a type error."
                if let Some(dup) = first_duplicate(variants.iter().map(|(k, _)| k)) {
                    return Err(Error::TypeError(
                        sloc.clone(),
                        format!("union type has duplicate alternative `{}`", dup),
                    ));
                }
                let mut kind = ty_type();
                for (_, payload) in variants {
                    if let Some(payload) = payload {
                        kind = cmax(&kind, &self.universe_of(payload)?);
                    }
                }
                Ok(Rc::new(kind))
            }
            // A union literal has the full union type it was constructed from
            Expr::UnionLiteral {
                constructor,
                value,
                union_type,
                ..
            } => {
                self.check_is_type(union_type)?;
                let ut = normalize(self.ctx, union_type);
                let variants = match &*ut {
                    Expr::UnionType { alts: variants, .. } => variants.clone(),
                    _ => {
                        return Err(Error::TypeError(
                            sloc,
                            "union literal's type is not a union".to_string(),
                        ))
                    }
                };
                match (
                    &value,
                    variants.iter().find(|(k, _)| k == constructor).cloned(),
                ) {
                    // Payload declared in the union type: check against it
                    (Some(v), Some((_, Some(payload)))) => {
                        let vt = self.infer(v)?;
                        if !self.eq_types(&vt, &payload) {
                            return Err(Error::TypeError(
                                sloc,
                                format!(
                                    "union literal payload has type {}, expected {}",
                                    vt, payload
                                ),
                            ));
                        }
                        Ok(ut)
                    }
                    // `< A = v >` parsed with a bare alternative: infer the
                    // payload type from the value and return the full union
                    (Some(v), Some((name, None))) => {
                        let vt = self.infer(v)?;
                        let mut out = variants;
                        let entry = out
                            .iter_mut()
                            .find(|(k, _)| k.as_ref() == name.as_ref())
                            .unwrap();
                        entry.1 = Some(vt.clone());
                        Ok(Rc::new(ty_union(out)))
                    }
                    // Bare alternative: the literal is the union type itself
                    (None, Some(_)) => Ok(ut),
                    (_, None) => Err(Error::TypeError(
                        sloc,
                        format!("union type has no alternative `{}`", constructor),
                    )),
                }
            }

            // --- Field access ---
            Expr::FieldAccess { record, field, .. } => {
                let record_ty = self.infer(record)?;
                // resolve let-aliases so `clang.cc` works when `clang`'s type
                // is an alias like `ClangTC`
                let record_ty = self.resolve(&record_ty);
                // Field selection on a union TYPE yields the constructor
                // (the record itself normalizes to a UnionType, of type Type)
                let union_type_expr: Option<Rc<Expr>> = match &*record_ty {
                    Expr::UnionType { .. } => Some(record_ty.clone()),
                    _ => {
                        let record_n = self.resolve(record);
                        match &*record_n {
                            Expr::UnionType { .. } => Some(record_n),
                            _ => None,
                        }
                    }
                };
                if let Some(union_ty) = union_type_expr {
                    let variants = match &*union_ty {
                        Expr::UnionType { alts: v, .. } => v.clone(),
                        _ => unreachable!(),
                    };
                    return match variants.iter().find(|(k, _)| k == field) {
                        // Bare alternative: the constructor is a value of
                        // the union type itself
                        Some((_, None)) => Ok(union_ty),
                        // Constructor: payload -> union; the binder is named
                        // after the alternative, as in the standard. The body
                        // sits under that binder, so a free occurrence of the
                        // same name in the union type has to shift out of its
                        // way: `< t : t >.t` is `forall (t : t) -> < t : t@1 >`.
                        Some((_, Some(payload))) => {
                            let mut binder = VarDef::new(field.clone(), sloc.clone());
                            Rc::get_mut(&mut binder).unwrap().declared_type = Some(payload.clone());
                            Ok(Rc::new(ty_forall(
                                binder,
                                Rc::new(shift(&union_ty, 1, field)),
                            )))
                        }
                        None => Err(Error::TypeError(
                            sloc,
                            format!("union type has no alternative `{}`", field),
                        )),
                    };
                }
                match &*record_ty {
                    Expr::RecordType { fields, .. } => {
                        match fields.iter().find(|(k, _)| k == field) {
                            Some((_, ty)) => Ok(ty.clone()),
                            None => Err(Error::TypeError(
                                sloc,
                                format!("record type has no field `{}`", field),
                            )),
                        }
                    }
                    other => Err(Error::TypeError(
                        sloc,
                        format!("field access on non-record of type {}", other),
                    )),
                }
            }

            // --- Projections ---
            Expr::ProjectByLabels { record, fields, .. } => {
                // `e.{ x, xs… }` requires `x ∉ { xs… }`
                if let Some(dup) = first_duplicate(fields.iter()) {
                    return Err(Error::TypeError(
                        sloc.clone(),
                        format!("duplicate projection field `{}`", dup),
                    ));
                }
                let record_ty = self.resolve(&self.infer(record)?);
                match &*record_ty {
                    Expr::RecordType {
                        fields: rfields, ..
                    } => {
                        let mut out: Vec<(Rc<str>, Rc<Expr>)> = Vec::new();
                        for f in fields {
                            match rfields.iter().find(|(k, _)| k == f) {
                                Some((_, ty)) => out.push((f.clone(), ty.clone())),
                                None => {
                                    return Err(Error::TypeError(
                                        sloc.clone(),
                                        format!("record type has no field `{}`", f),
                                    ))
                                }
                            }
                        }
                        out.sort_by(|a, b| a.0.cmp(&b.0));
                        Ok(Rc::new(ty_record(out)))
                    }
                    other => Err(Error::TypeError(
                        sloc,
                        format!("projection on non-record of type {}", other),
                    )),
                }
            }
            Expr::ProjectByType {
                record, selector, ..
            } => {
                // The result type is the selector's record type, and the
                // record must have every field the selector names with the
                // same type — otherwise the projection normalizes to a stuck
                // ill-typed term (`{ a = 1 }.{ b : Natural }` has no `b`).
                let record_ty = self.resolve(&self.infer(record)?);
                let s = self.resolve(selector);
                let wanted = match &*s {
                    Expr::RecordType { fields, .. } => fields,
                    other => {
                        return Err(Error::TypeError(
                            sloc,
                            format!("projection by non-record-type {}", other),
                        ))
                    }
                };
                let have = match &*record_ty {
                    Expr::RecordType { fields, .. } => fields,
                    other => {
                        return Err(Error::TypeError(
                            record.sloc().clone(),
                            format!("projection on non-record of type {}", other),
                        ))
                    }
                };
                for (name, want) in wanted {
                    match have.iter().find(|(k, _)| k == name) {
                        Some((_, got)) if self.eq_types(got, want) => {}
                        Some((_, got)) => {
                            return Err(Error::TypeError(
                                want.sloc().clone(),
                                format!(
                                    "projection field `{}` has type {}, expected {}",
                                    name, got, want
                                ),
                            ))
                        }
                        None => {
                            return Err(Error::TypeError(
                                sloc.clone(),
                                format!("missing record field `{}`", name),
                            ))
                        }
                    }
                }
                Ok(s)
            }

            // --- with ---
            Expr::FieldModification {
                record,
                path,
                value,
                ..
            } => {
                let record_ty = self.resolve(&self.infer(record)?);
                let value_ty = self.infer(value)?;
                let new_ty = self.with_on_type(&record_ty, path, &value_ty, &sloc)?;
                Ok(Rc::new(new_ty))
            }

            // --- Lists ---
            Expr::ListLiteral {
                elems: elements, ..
            } => {
                let first = elements.first().ok_or_else(|| {
                    Error::TypeError(
                        sloc.clone(),
                        "empty list literal requires a type annotation (`[] : List T`)".to_string(),
                    )
                })?;
                let elem_ty = self.infer(first)?;
                for e in &elements[1..] {
                    let et = self.infer(e)?;
                    if !self.eq_types(&et, &elem_ty) {
                        return Err(Error::TypeError(
                            e.sloc().clone(),
                            format!("list elements have different types: {} vs {}", elem_ty, et),
                        ));
                    }
                }
                Ok(list_of(&elem_ty))
            }
            Expr::EmptyList { annot, .. } => {
                let annot_n = self.resolve(annot);
                match &*annot_n {
                    Expr::ListType { .. } => Ok(annot_n),
                    _ => Err(Error::TypeError(
                        sloc,
                        "empty list annotation must be a List type".to_string(),
                    )),
                }
            }

            // --- Optionals ---
            Expr::OptionalSome { value, .. } => {
                let ty = self.infer(value)?;
                // `Γ ⊢ a : A   Γ ⊢ A : Type` — `Some ({=} with x = Bool)` has
                // `A = { x : Type }`, which is a Kind, so it is ill-typed
                if !matches!(self.universe_of(&ty)?, Expr::TypeType { .. }) {
                    return Err(Error::TypeError(
                        sloc.clone(),
                        format!("Some requires a term whose type is a Type, found {}", ty),
                    ));
                }
                Ok(optional_of(&ty))
            }
            Expr::OptionalNone { elem_type: ty, .. } => {
                self.check_is_type(ty)?;
                Ok(optional_of(&self.resolve(ty)))
            }

            // --- Operators ---
            Expr::Add {
                left: a, right: b, ..
            }
            | Expr::Subtract {
                left: a, right: b, ..
            }
            | Expr::Multiply {
                left: a, right: b, ..
            }
            | Expr::Divide {
                left: a, right: b, ..
            }
            | Expr::Modulo {
                left: a, right: b, ..
            } => self.both_natural(a, b, &ty_nat()),
            Expr::Less {
                left: a, right: b, ..
            }
            | Expr::LessOrEqual {
                left: a, right: b, ..
            }
            | Expr::Greater {
                left: a, right: b, ..
            }
            | Expr::GreaterOrEqual {
                left: a, right: b, ..
            } => self.both_natural(a, b, &ty_bool()),
            Expr::And {
                left: a, right: b, ..
            }
            | Expr::Or {
                left: a, right: b, ..
            } => self.both(a, b, &ty_bool(), &ty_bool()),
            Expr::Not { operand: a, .. } => {
                let ty = self.infer(a)?;
                self.expect(&ty, &ty_bool(), a)?;
                Ok(Rc::new(ty_bool()))
            }
            Expr::Equal {
                left: a, right: b, ..
            }
            | Expr::NotEqual {
                left: a, right: b, ..
            } => {
                let at = self.infer(a)?;
                let bt = self.infer(b)?;
                if !self.eq_types(&at, &bt) {
                    return Err(Error::TypeError(
                        sloc.clone(),
                        format!("comparison of different types: {} vs {}", at, bt),
                    ));
                }
                Ok(Rc::new(ty_bool()))
            }
            Expr::TextConcat {
                left: a, right: b, ..
            } => self.both(a, b, &ty_text(), &ty_text()),

            Expr::ListAppend { list, element, .. } => {
                let lt = self.resolve(&self.infer(list)?);
                let rt = self.resolve(&self.infer(element)?);
                match (list_elem(&lt), list_elem(&rt)) {
                    (Some(le), Some(re)) => {
                        if self.eq_types(&le, &re) {
                            Ok(lt)
                        } else {
                            Err(Error::TypeError(
                                sloc,
                                format!("list append of different element types: {} vs {}", lt, rt),
                            ))
                        }
                    }
                    // name the operand that is not a list, not the left one
                    (None, _) => Err(Error::TypeError(
                        list.sloc().clone(),
                        format!("list append on non-list: {}", lt),
                    )),
                    (_, None) => Err(Error::TypeError(
                        element.sloc().clone(),
                        format!("list append on non-list: {}", rt),
                    )),
                }
            }

            // --- Record operators ---
            Expr::Combine { left, right, .. } | Expr::CombineTypes { left, right, .. } => {
                // Type-level: both operands normalize to record types themselves
                let l = normalize(self.ctx, left);
                let r = normalize(self.ctx, right);
                if matches!(&*l, Expr::RecordType { .. }) && matches!(&*r, Expr::RecordType { .. })
                {
                    let combined = combine_record_types(&l, &r).ok_or_else(|| {
                        Error::TypeError(
                            sloc.clone(),
                            format!("combine of non-record types: {} ∧ {}", l, r),
                        )
                    })?;
                    let kind = self.kind_of_record_fields(&combined)?;
                    return Ok(Rc::new(kind));
                }
                // Term-level: combine the inferred record types
                let lt = self.infer(left)?;
                let rt = self.infer(right)?;
                let combined =
                    combine_record_types(&normalize(self.ctx, &lt), &normalize(self.ctx, &rt))
                        .ok_or_else(|| {
                            Error::TypeError(
                                sloc.clone(),
                                format!("combine of non-record types: {} ∧ {}", lt, rt),
                            )
                        })?;
                Ok(Rc::new(ty_record(combined)))
            }
            Expr::Prefer { left, right, .. } => {
                let lt = self.infer(left)?;
                let rt = self.infer(right)?;
                let lt_n = normalize(self.ctx, &lt);
                let rt_n = normalize(self.ctx, &rt);
                let merged = prefer_record_types(&lt_n, &rt_n).ok_or_else(|| {
                    Error::TypeError(
                        sloc.clone(),
                        format!("prefer of non-record types: {} // {}", lt, rt),
                    )
                })?;
                Ok(Rc::new(ty_record(merged)))
            }

            // --- merge ---
            Expr::Merge {
                handlers,
                union,
                annot,
                ..
            } => {
                let union_ty = self.resolve(&self.infer(union)?);
                // `Optional a` merges like the union `< None | Some : a >`
                let opt_variants;
                let variants: &[(Rc<str>, Option<Rc<Expr>>)] = match &*union_ty {
                    Expr::UnionType { alts: variants, .. } => variants.as_slice(),
                    Expr::OptionalType { elem_type: a, .. } => {
                        opt_variants = vec![
                            (Rc::from(BUILTIN_NONE), None),
                            (Rc::from(BUILTIN_SOME), Some(a.clone())),
                        ];
                        &opt_variants
                    }
                    other => {
                        return Err(Error::TypeError(
                            union.sloc().clone(),
                            format!("merge expects a union-typed argument, found {}", other),
                        ))
                    }
                };
                let handler_ty = self.resolve(&self.infer(handlers)?);
                let hfields = match &*handler_ty {
                    Expr::RecordType { fields, .. } => fields.clone(),
                    other => {
                        return Err(Error::TypeError(
                            handlers.sloc().clone(),
                            format!("merge handlers must be a record, found {}", other),
                        ))
                    }
                };

                let mut result: Option<Rc<Expr>> = None;
                for (name, payload) in variants {
                    // the missing handler is a hole in the handlers record
                    let handler = hfields.iter().find(|(k, _)| k == name).ok_or_else(|| {
                        Error::TypeError(
                            handlers.sloc().clone(),
                            format!("merge is missing a handler for `{}`", name),
                        )
                    })?;
                    let expected: Rc<Expr> = match payload {
                        // Bare alternative: handler is the result value
                        None => handler.1.clone(),
                        Some(payload) => {
                            // Handler must be payload -> result
                            let ht = normalize(self.ctx, &handler.1);
                            match &*ht {
                                Expr::Forall { binder, body, .. } => {
                                    let dom = binder
                                        .declared_type
                                        .as_ref()
                                        .ok_or_else(|| missing_annotation("handler", &sloc))?;
                                    if !self.eq_types(dom, payload) {
                                        return Err(Error::TypeError(
                                            sloc.clone(),
                                            format!(
                                                "handler `{}` expects {}, alternative carries {}",
                                                name, dom, payload
                                            ),
                                        ));
                                    }
                                    // the codomain sits under the handler's
                                    // binder; the merge result is outside it
                                    Rc::new(crate::eval::shift_down(body, &binder.name))
                                }
                                other => {
                                    return Err(Error::TypeError(
                                        sloc.clone(),
                                        format!(
                                            "handler `{}` must be a function, found {}",
                                            name, other
                                        ),
                                    ))
                                }
                            }
                        }
                    };
                    if let Some(prev) = &result {
                        if !self.eq_types(prev, &expected) {
                            return Err(Error::TypeError(
                                sloc.clone(),
                                format!(
                                    "merge handlers produce different types: {} vs {}",
                                    prev, expected
                                ),
                            ));
                        }
                    } else {
                        result = Some(expected);
                    }
                }

                match (result, annot) {
                    (Some(r), Some(a)) => {
                        if !self.eq_types(&r, a) {
                            return Err(Error::TypeError(
                                sloc,
                                format!("merge annotation {} does not match inferred {}", a, r),
                            ));
                        }
                        Ok(r)
                    }
                    (Some(r), None) => Ok(r),
                    (None, Some(a)) => {
                        self.check_is_type(a)?;
                        Ok(self.resolve(a))
                    }
                    (None, None) => Err(Error::TypeError(
                        sloc,
                        "cannot infer the result type of merging an empty union; \
                         add an annotation: `merge x y : T`"
                            .to_string(),
                    )),
                }
            }

            // --- toMap ---
            Expr::ToMap { record, annot, .. } => {
                let record_ty = self.resolve(&self.infer(record)?);
                let fields = match &*record_ty {
                    Expr::RecordType { fields, .. } => fields,
                    other => {
                        return Err(Error::TypeError(
                            record.sloc().clone(),
                            format!("toMap expects a record, found {}", other),
                        ))
                    }
                };
                let mut value_ty: Option<Rc<Expr>> = None;
                for (_, ty) in fields {
                    if let Some(prev) = &value_ty {
                        if !self.eq_types(prev, ty) {
                            return Err(Error::TypeError(
                                sloc.clone(),
                                "toMap record fields have different types".to_string(),
                            ));
                        }
                    } else {
                        value_ty = Some(ty.clone());
                    }
                }
                let value_ty = match value_ty {
                    Some(t) => t,
                    None => {
                        // Empty record: the annotation is required and is the result
                        return match annot {
                            Some(a) => {
                                self.check_is_type(a)?;
                                Ok(self.resolve(a))
                            }
                            None => Err(Error::TypeError(
                                sloc.clone(),
                                "cannot infer toMap of an empty record; add an annotation"
                                    .to_string(),
                            )),
                        };
                    }
                };
                let entry = Rc::new(ty_record(vec![
                    (Rc::from(MAP_KEY_FIELD), Rc::new(ty_text())),
                    (Rc::from(MAP_VALUE_FIELD), value_ty.clone()),
                ]));
                let result = list_of(&entry);
                if let Some(a) = annot {
                    if !self.eq_types(&result, a) {
                        return Err(Error::TypeError(
                            sloc,
                            format!("toMap annotation {} does not match inferred {}", a, result),
                        ));
                    }
                }
                Ok(result)
            }

            // --- Assert ---
            Expr::Assert {
                expr,
                type_annotation,
                ..
            } => {
                self.check_is_type(type_annotation)?;
                let expr_ty = self.infer(expr)?;
                if !self.is_subtype(&expr_ty, type_annotation) {
                    return Err(Error::TypeError(
                        sloc,
                        format!(
                            "assert failed: expression has type {}, asserted {}",
                            expr_ty, type_annotation
                        ),
                    ));
                }
                // `assert : e : T` has type `T`, like an annotation
                Ok(self.resolve(type_annotation))
            }
            Expr::AssertEquiv { left, right, .. } => {
                let lt = self.infer(left)?;
                let rt = self.infer(right)?;
                if !self.eq_types(&lt, &rt) {
                    return Err(Error::TypeError(
                        sloc,
                        format!(
                            "assert equivalence failed: {} has type {}, {} has type {}",
                            left, lt, right, rt
                        ),
                    ));
                }
                // `assert : a ≡ b` has type `a ≡ b`
                Ok(Rc::new(ty_equiv(left.clone(), right.clone())))
            }

            // Interpolated text: all embedded expressions must be Text
            Expr::InterpolatedText { parts, .. } => {
                for part in parts {
                    if let crate::ast::InterpolationPart::Expr(e) = part {
                        let ty = self.infer(e)?;
                        self.expect(&ty, &ty_text(), e)?;
                    }
                }
                Ok(Rc::new(ty_text()))
            }

            // --- Unresolved imports (resolve_imports must run first) ---
            Expr::Import { .. } | Expr::ImportAlt { .. } => Err(Error::TypeError(
                sloc,
                "unresolved import — run Context::resolve_imports first".to_string(),
            )),

            // Deferred AST shapes (parser never produces these today)
            // `x ≡ y : Type` when both sides are terms of the same type
            Expr::TypeEquiv { left, right, .. } => {
                let lt = self.infer(left)?;
                let rt = self.infer(right)?;
                // both sides must be terms (their types are types, not Kind/Sort)
                if !matches!(self.universe_of(&lt)?, Expr::TypeType { .. }) {
                    return Err(Error::TypeError(
                        left.sloc().clone(),
                        "equivalence requires terms (not types)".to_string(),
                    ));
                }
                if !self.eq_types(&lt, &rt) {
                    return Err(Error::TypeError(
                        sloc,
                        format!("equivalence type mismatch: {} vs {}", lt, rt),
                    ));
                }
                Ok(Rc::new(ty_type()))
            }
            // defensive: unreachable today — neither the parser nor the
            // normalizer constructs `TypeApp`
            Expr::TypeApp { .. } => Err(Error::TypeError(
                sloc,
                "unsupported expression form".to_string(),
            )),
        }
    }

    // -- helpers --

    fn infer_var(&self, v: &Var, sloc: &SLoc) -> Result<Rc<Expr>, Error> {
        if let Some(def) = &v.def {
            // Cached type (set when the enclosing binder was inferred)
            if let Some(cached) = def.ty.borrow().as_ref() {
                let cached = Rc::clone(cached);
                return Ok(self.shift_into_scope(&cached, def));
            }
            if let Some(annot) = &def.declared_type {
                let resolved = self.resolve(annot);
                return Ok(self.shift_into_scope(&resolved, def));
            }
            return Err(Error::TypeError(
                sloc.clone(),
                format!("unbound variable: {}", v.name),
            ));
        }
        // Free variable: a primitive constant or a registered builtin. The
        // resolved node carries the variable's sloc so `Sort`'s "not typeable"
        // error and the builtin cache behave exactly as before.
        let resolved = self.ctx.resolve_free_name(&v.name).ok_or_else(|| {
            Error::TypeError(sloc.clone(), format!("unbound variable: {}", v.name))
        })?;
        self.infer(&Rc::new(resolved.with_sloc(sloc.clone())))
    }

    fn push_binder(&self, binder: &Rc<VarDef>) {
        self.stack.borrow_mut().push(Rc::clone(binder));
        *self
            .name_counts
            .borrow_mut()
            .entry(binder.name.clone())
            .or_insert(0) += 1;
    }

    fn pop_binder(&self) {
        let binder = self
            .stack
            .borrow_mut()
            .pop()
            .expect("binder stack underflow");
        let mut counts = self.name_counts.borrow_mut();
        if let Some(n) = counts.get_mut(&binder.name) {
            *n -= 1;
            if *n == 0 {
                counts.remove(&binder.name);
            }
        }
    }

    /// Shift a binder's stored type into the current scope.
    ///
    /// A binder's type is written in the binder's own scope, so a free name
    /// with more same-named binders between the binder it refers to and the
    /// use site needs a higher de Bruijn index: in
    /// `\(x : Type) -> \(x : Bool -> x -> x) -> \(x : x@1) -> x@1 False x`
    /// the middle `x`'s type is used two `x` binders deep, so its `x` is
    /// `x@2` there, not `x@0`.
    fn shift_into_scope(&self, ty: &Rc<Expr>, binder: &Rc<VarDef>) -> Rc<Expr> {
        let stack = self.stack.borrow();
        if self.name_counts.borrow().len() == stack.len() {
            return Rc::clone(ty);
        }
        // `ty` is written in `binder`'s own scope, i.e. `stack[..pos]`
        let Some(pos) = stack.iter().position(|b| Rc::ptr_eq(b, binder)) else {
            return Rc::clone(ty);
        };
        shift_free(ty, &stack[pos..])
    }

    fn builtin_type(&self, name: &str, sloc: &SLoc) -> Result<Rc<Expr>, Error> {
        if let Some(cached) = self.builtin_cache.borrow().get(name) {
            return Ok(cached.clone());
        }
        let sig = self
            .ctx
            .builtin_type_sig(name)
            .ok_or_else(|| Error::TypeError(sloc.clone(), format!("unknown builtin: {}", name)))?;
        let ty = normalize(self.ctx, &sig);
        self.builtin_cache
            .borrow_mut()
            .insert(name.to_string(), ty.clone());
        Ok(ty)
    }

    /// Check that a node is a type (its type is a universe), return the universe
    fn universe_of(&self, node: &Expr) -> Result<Expr, Error> {
        let ty = self.infer(node)?;
        let ty = normalize(self.ctx, &ty);
        match &*ty {
            Expr::TypeType { .. } | Expr::KindType { .. } | Expr::SortType { .. } => {
                Ok((*ty).clone())
            }
            other => Err(Error::TypeError(
                node.sloc().clone(),
                format!("expected a type, found a term of type {}", other),
            )),
        }
    }

    fn check_is_type(&self, node: &Expr) -> Result<(), Error> {
        self.universe_of(node).map(|_| ())
    }

    /// Kind of a record type: the cmax of its field kinds
    fn kind_of_record_fields(&self, fields: &[(Rc<str>, Rc<Expr>)]) -> Result<Expr, Error> {
        let mut kind = ty_type();
        for (_, ty) in fields {
            kind = cmax(&kind, &self.universe_of(ty)?);
        }
        Ok(kind)
    }

    /// Resolve `Var` nodes whose binder carries a let value (`let T = Natural
    /// in 1 : T`) to that value, so subtype checks see through aliases
    fn resolve_aliases(&self, node: &Rc<Expr>) -> Rc<Expr> {
        fn go(tc: &TypeChecker, node: &Rc<Expr>) -> Rc<Expr> {
            if let Expr::Var { var: v, .. } = &**node {
                if let Some(def) = &v.def {
                    if let Some(val) = &def.value {
                        // binder.value may still hold unresolved imports
                        // (the parser sets it before resolve_imports runs);
                        // resolve, then substitute transitively and normalize
                        // so field projections on the value actually fire.
                        // Memoized per binder: the value subtree can be large.
                        let key = Rc::as_ptr(def) as usize;
                        if let Some((_, cached)) = tc.alias_cache.borrow().get(&key) {
                            return Rc::clone(cached);
                        }
                        let resolved = tc
                            .ctx
                            .resolve_imports(val)
                            .unwrap_or_else(|_| Rc::clone(val));
                        let r = normalize(tc.ctx, &go(tc, &normalize(tc.ctx, &resolved)));
                        // keep the binder alive next to its alias: a bare
                        // address could be reused by a later binder
                        tc.alias_cache
                            .borrow_mut()
                            .insert(key, (Rc::clone(def), Rc::clone(&r)));
                        return r;
                    }
                }
            }
            match &**node {
                // map_children requires callers to rebuild binders; recurse
                // into binder bodies directly instead
                Expr::Lambda { binder, body, .. } => {
                    let b = crate::eval::rebuild_binder(binder, |t| go(tc, t));
                    Rc::new(Expr::Lambda {
                        binder: b,
                        body: go(tc, body),
                        sloc: node.sloc().clone(),
                    })
                }
                Expr::Forall { binder, body, .. } => {
                    let b = crate::eval::rebuild_binder(binder, |t| go(tc, t));
                    Rc::new(Expr::Forall {
                        binder: b,
                        body: go(tc, body),
                        sloc: node.sloc().clone(),
                    })
                }
                Expr::Let {
                    binder,
                    value,
                    body,
                    ..
                } => {
                    let b = crate::eval::rebuild_binder(binder, |t| go(tc, t));
                    Rc::new(Expr::Let {
                        binder: b,
                        value: go(tc, value),
                        body: go(tc, body),
                        sloc: node.sloc().clone(),
                    })
                }
                _ => match crate::eval::map_children(node, &mut |c| go(tc, c)) {
                    Some(e) => Rc::new(e.with_sloc(node.sloc().clone())),
                    None => Rc::clone(node),
                },
            }
        }
        go(self, node)
    }

    /// Resolve let-aliases, then normalize: the canonical form of a type.
    /// Every type `infer` returns goes through here, so no alias leaks out.
    fn resolve(&self, e: &Rc<Expr>) -> Rc<Expr> {
        normalize(self.ctx, &self.resolve_aliases(e))
    }

    /// Type equality. This is the *only* equality test the checker uses:
    /// `judgmental_eq` is alias-blind, so mixing the two would reject
    /// `let T = Natural in 1 == (1 : T)` for no reason.
    fn eq_types(&self, a: &Rc<Expr>, b: &Rc<Expr>) -> bool {
        // both sides are normalized here, so alpha-equivalence is the whole
        // test: `judgmental_eq` would normalize them a second time
        alpha_eq(&self.resolve(a), &self.resolve(b))
    }

    /// Subtype check with union width subtyping: `< A : T >` <: `< A : T | B : U >`
    fn is_subtype(&self, sub: &Rc<Expr>, sup: &Rc<Expr>) -> bool {
        let s = self.resolve(sub);
        let p = self.resolve(sup);
        self.subtype_of(&s, &p)
    }

    /// Why `found` fails to be a subtype of `expected`, and where to point the
    /// caret: the offending field of the annotation when both sides are
    /// records, else `fallback`.
    ///
    /// Printing both types in full is useless on a real config: a `let cfg :
    /// Schema = ...` mismatch dumps two multi-kilobyte record types and the
    /// one field that differs is invisible. When both sides are records,
    /// report the first field path that disagrees instead.
    fn mismatch_detail(
        &self,
        found: &Rc<Expr>,
        expected: &Rc<Expr>,
        fallback: &SLoc,
    ) -> (String, SLoc) {
        let f = self.resolve(found);
        let e = self.resolve(expected);
        match self.subtype_diff(&f, &e, "") {
            // the annotation's own field carries a real sloc; a synthesized
            // type has none, so fall back to the caller's coarse span
            Some((detail, at)) if at != SLoc::unknown() => (detail, at),
            Some((detail, _)) => (detail, fallback.clone()),
            None => (
                format!("expected {}, found {}", expected, found),
                fallback.clone(),
            ),
        }
    }

    /// First field path where `sub` stops being a subtype of `sup`, the two
    /// types at that point, and the location of the offending side. `None`
    /// when they agree, or when the top level is not a record (the caller
    /// then prints both types in full).
    fn subtype_diff(&self, sub: &Expr, sup: &Expr, path: &str) -> Option<(String, SLoc)> {
        let (Expr::RecordType { fields: sf, .. }, Expr::RecordType { fields: pf, .. }) =
            (&sub, &sup)
        else {
            return if path.is_empty() || self.subtype_of(sub, sup) {
                None
            } else {
                Some((
                    format!("{}: expected {}, found {}", path, sup, sub),
                    sup.sloc(),
                ))
            };
        };
        for (k, sv) in sf {
            let p = if path.is_empty() {
                k.to_string()
            } else {
                format!("{}.{}", path, k)
            };
            match pf.iter().find(|(k2, _)| k2 == k) {
                Some((_, pv)) => {
                    if let Some(d) = self.subtype_diff(sv, pv, &p) {
                        return Some(d);
                    }
                }
                None => return Some((format!("{}: field is missing", p), sv.sloc())),
            }
        }
        None
    }

    /// `is_subtype` on two already-normal types: the recursive cases stay
    /// inside the normalized trees, so nothing here needs normalizing again.
    fn subtype_of(&self, s: &Expr, p: &Expr) -> bool {
        match (s, p) {
            // `Any` is a top type: every type is a subtype of it. It is only
            // a subtype of itself, which the fallthrough `alpha_eq` covers
            // (builtins compare by name).
            (_, Expr::Builtin { name, .. }) if name.as_ref() == BUILTIN_ANY => true,
            (Expr::UnionType { alts: sv, .. }, Expr::UnionType { alts: pv, .. }) => {
                sv.iter()
                    .all(|(k, sp)| match pv.iter().find(|(k2, _)| k2 == k) {
                        Some((_, pp)) => match (sp, pp) {
                            (Some(a), Some(b)) => alpha_eq(a, b),
                            (None, None) => true,
                            _ => false,
                        },
                        None => false,
                    })
            }
            // record width + depth subtyping: left fields must all be present
            // on the right with subtypes
            (Expr::RecordType { fields: sf, .. }, Expr::RecordType { fields: pf, .. }) => sf
                .iter()
                .all(|(k, sv)| match pf.iter().find(|(k2, _)| k2 == k) {
                    Some((_, pv)) => self.subtype_of(sv, pv),
                    None => false,
                }),
            _ => alpha_eq(s, p),
        }
    }

    /// Type of `record_ty with path = value`: single-component paths
    /// replace/add the field; longer paths recurse; `?` descends into `Optional`.
    fn with_on_type(
        &self,
        record_ty: &Expr,
        path: &[crate::ast::PathComponent],
        value_ty: &Expr,
        sloc: &SLoc,
    ) -> Result<Expr, Error> {
        use crate::ast::PathComponent;
        let (first, rest) = match path.split_first() {
            Some(pair) => pair,
            None => return Ok(record_ty.clone()),
        };
        match first {
            PathComponent::Label(field) => {
                let mut fields = match &record_ty {
                    Expr::RecordType { fields, .. } => fields.clone(),
                    other => {
                        return Err(Error::TypeError(
                            sloc.clone(),
                            format!("with on non-record of type {}", other),
                        ))
                    }
                };
                match fields.iter_mut().find(|(k, _)| k == field) {
                    // Existing field: `with` replaces its type (like `//`)
                    Some(entry) if rest.is_empty() => {
                        entry.1 = Rc::new(value_ty.clone());
                    }
                    Some(entry) => {
                        let inner_ty = normalize(self.ctx, &entry.1);
                        let new_inner = self.with_on_type(&inner_ty, rest, value_ty, sloc)?;
                        entry.1 = Rc::new(new_inner);
                    }
                    None => {
                        let base = if rest.is_empty() {
                            (*value_ty).clone()
                        } else {
                            // create the intermediate record type
                            self.with_on_type(&ty_record(Vec::new()), rest, value_ty, sloc)?
                        };
                        fields.push((field.clone(), Rc::new(base)));
                        fields.sort_by(|a, b| a.0.cmp(&b.0));
                    }
                }
                Ok(ty_record(fields))
            }
            PathComponent::DescendOptional => {
                let elem = match &record_ty {
                    Expr::OptionalType { elem_type: arg, .. } => Rc::clone(arg),
                    other => {
                        return Err(Error::TypeError(
                            sloc.clone(),
                            format!("with ? on non-Optional of type {}", other),
                        ))
                    }
                };
                let new_elem = if rest.is_empty() {
                    Rc::new(value_ty.clone())
                } else {
                    Rc::new(self.with_on_type(&elem, rest, value_ty, sloc)?)
                };
                // "An `Optional` update using the `with` keyword must preserve
                // the type of the inner value" — `T₀ ≡ T₁`. The restriction
                // exists because beta-reduction has no type information, so
                // `None with ? = v` could not otherwise be given a type.
                if !self.eq_types(&new_elem, &elem) {
                    return Err(Error::TypeError(
                        sloc.clone(),
                        format!(
                            "with ? must preserve the Optional element type: {} vs {}",
                            elem, new_elem
                        ),
                    ));
                }
                Ok((*optional_of(&elem)).clone())
            }
        }
    }

    fn both_natural(&self, a: &Expr, b: &Expr, result: &Expr) -> Result<Rc<Expr>, Error> {
        let at = self.infer(a)?;
        self.expect(&at, &ty_nat(), a)?;
        let bt = self.infer(b)?;
        self.expect(&bt, &ty_nat(), b)?;
        Ok(Rc::new(result.clone()))
    }

    /// Both operands must have type `expected`; the result has type `result`
    fn both(&self, a: &Expr, b: &Expr, expected: &Expr, result: &Expr) -> Result<Rc<Expr>, Error> {
        let at = self.infer(a)?;
        self.expect(&at, expected, a)?;
        let bt = self.infer(b)?;
        self.expect(&bt, expected, b)?;
        Ok(Rc::new(result.clone()))
    }

    fn expect(&self, actual: &Rc<Expr>, expected: &Expr, node: &Expr) -> Result<(), Error> {
        if self.eq_types(actual, &Rc::new(expected.clone())) {
            Ok(())
        } else {
            Err(Error::TypeError(
                node.sloc().clone(),
                format!("expected {}, found {}", expected, actual),
            ))
        }
    }
}

fn missing_annotation(what: &str, sloc: &SLoc) -> Error {
    Error::TypeError(sloc.clone(), format!("{} requires a type annotation", what))
}

/// Is this application head the `showConstructor` builtin? A bound
/// `showConstructor` shadows it.
fn is_show_constructor(head: &Expr) -> bool {
    match head {
        Expr::Builtin { name, .. } => name.as_ref() == SHOW_CONSTRUCTOR,
        Expr::Var { var: v, .. } => v.def.is_none() && v.name.as_ref() == SHOW_CONSTRUCTOR,
        _ => false,
    }
}

/// Element type of a normalized `List T` type
fn list_elem(list_ty: &Expr) -> Option<Rc<Expr>> {
    match &list_ty {
        Expr::ListType { elem_type: arg, .. } => Some(arg.clone()),
        _ => None,
    }
}

/// Fields of a record type, if `n` is one; borrowed so the merge below does
/// not copy the list first
fn record_type_fields(n: &Expr) -> Option<&[(Rc<str>, Rc<Expr>)]> {
    match &n {
        Expr::RecordType { fields: f, .. } => Some(f),
        _ => None,
    }
}

/// Combine two record types recursively (used by `∧` and `⩓` on types)
fn combine_record_types(a: &Expr, b: &Expr) -> Option<Vec<(Rc<str>, Rc<Expr>)>> {
    crate::eval::merge_fields(
        record_type_fields(a)?,
        record_type_fields(b)?,
        &mut |av, bv| combine_record_types(av, bv).map(|m| Rc::new(ty_record(m))),
    )
}

/// Right-biased shallow merge of two record types (`//`)
fn prefer_record_types(a: &Expr, b: &Expr) -> Option<Vec<(Rc<str>, Rc<Expr>)>> {
    crate::eval::merge_fields(
        record_type_fields(a)?,
        record_type_fields(b)?,
        &mut |_, bv| Some(Rc::clone(bv)),
    )
}

/// The first key that appears more than once, if any. The standard makes
/// duplicate record-type fields, duplicate union alternatives and duplicate
/// projection labels type errors.
fn first_duplicate<'a, I: Iterator<Item = &'a Rc<str>>>(mut keys: I) -> Option<&'a Rc<str>> {
    let mut seen: HashSet<&str> = HashSet::new();
    keys.find(|&k| !seen.insert(k.as_ref())).map(|v| v as _)
}

/// Convenience: parse-free entry point is not provided here; use
/// [`TypeChecker::check`] on a parsed node. This free function checks a
/// source string directly.
pub fn typecheck(ctx: &Context, node: &Expr) -> Result<Rc<Expr>, Error> {
    typecheck_rc(ctx, &Rc::new(node.clone()))
}

/// `typecheck` for a caller that already holds the tree behind an `Rc`: the
/// re-link walk shares every subtree it does not have to touch, so this avoids
/// copying the whole expression first.
/// `sub <: sup` for two closed, already-normal types — used by builtin eval
/// (`Any/to`) which runs inside `eval_builtin` without a live checker.
pub(crate) fn is_subtype(ctx: &Context, sub: &Rc<Expr>, sup: &Rc<Expr>) -> bool {
    TypeChecker::new(ctx).is_subtype(sub, sup)
}

pub fn typecheck_rc(ctx: &Context, node: &Rc<Expr>) -> Result<Rc<Expr>, Error> {
    // Re-link Var.def pointers once up front so the Let arm can infer the
    // body in place (def-based variable lookup) instead of substituting the
    // let value into the body — substitution duplicates the body per nested
    // let and makes typechecking quadratic in let depth.
    let node = crate::eval::relink_rc(node);
    TypeChecker::new(ctx).check(&node)
}

/// Raise the de Bruijn index of every variable in `node` by the number of
/// same-named binders in `outer` plus the number of same-named binders inside
/// `node` above the use site. `outer` is the binder stack from the scope the
/// node was written in up to the use site, so a variable bound outside it is
/// already in the right scope and is left alone.
fn shift_free(node: &Rc<Expr>, outer: &[Rc<VarDef>]) -> Rc<Expr> {
    fn go(node: &Rc<Expr>, outer: &[Rc<VarDef>], local: &mut Vec<Rc<VarDef>>) -> Rc<Expr> {
        let sloc = node.sloc().clone();
        match &**node {
            Expr::Var { var: v, .. } => {
                // A free variable is a builtin or a global: never shifted.
                if v.def.is_none() {
                    return Rc::clone(node);
                }
                // Counted by name, not by `def` identity: a type built by the
                // checker may carry a fresh binder object for a scope whose
                // variables still point at the original one.
                let local_same = local.iter().filter(|b| b.name == v.name).count();
                if v.index < local_same {
                    // bound inside the node: already in the right scope
                    return Rc::clone(node);
                }
                let shift = outer.iter().filter(|b| b.name == v.name).count() + local_same;
                if shift == 0 {
                    return Rc::clone(node);
                }
                Rc::new(Expr::Var {
                    var: Var {
                        name: v.name.clone(),
                        index: v.index + shift,
                        def: v.def.clone(),
                    },
                    sloc,
                })
            }
            Expr::Lambda { binder, body, .. } | Expr::Forall { binder, body, .. } => {
                let declared = binder.declared_type.as_ref().map(|t| go(t, outer, local));
                local.push(Rc::clone(binder));
                let new_body = go(body, outer, local);
                local.pop();
                let declared_same = match (&declared, &binder.declared_type) {
                    (Some(a), Some(b)) => Rc::ptr_eq(a, b),
                    (None, None) => true,
                    _ => false,
                };
                if declared_same && Rc::ptr_eq(&new_body, body) {
                    return Rc::clone(node);
                }
                let binder = Rc::new(VarDef {
                    name: binder.name.clone(),
                    sloc: binder.sloc.clone(),
                    declared_type: declared,
                    value: binder.value.clone(),
                    ty: core::cell::RefCell::new(binder.ty.borrow().clone()),
                });
                Rc::new(match &**node {
                    Expr::Lambda { .. } => Expr::Lambda {
                        binder,
                        body: new_body,
                        sloc,
                    },
                    _ => Expr::Forall {
                        binder,
                        body: new_body,
                        sloc,
                    },
                })
            }
            Expr::Let {
                binder,
                value,
                body,
                ..
            } => {
                let new_value = go(value, outer, local);
                local.push(Rc::clone(binder));
                let new_body = go(body, outer, local);
                local.pop();
                if Rc::ptr_eq(&new_value, value) && Rc::ptr_eq(&new_body, body) {
                    return Rc::clone(node);
                }
                Rc::new(Expr::Let {
                    binder: Rc::clone(binder),
                    value: new_value,
                    body: new_body,
                    sloc,
                })
            }
            other => match crate::eval::map_children(other, &mut |c| go(c, outer, local)) {
                Some(e) => Rc::new(e.with_sloc(sloc)),
                None => Rc::clone(node),
            },
        }
    }
    go(node, outer, &mut Vec::new())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ast::Parser;

    fn check_str(s: &str) -> Result<Rc<Expr>, Error> {
        let ctx = Context::new();
        let node = Parser::parse_source(s).expect("parse failed");
        typecheck(&ctx, &node)
    }

    fn ty_str(s: &str) -> String {
        format!("{}", check_str(s).expect("typecheck failed"))
    }

    fn err_str(s: &str) -> String {
        format!("{}", check_str(s).expect_err("expected type error"))
    }

    #[test]
    fn literals() {
        assert_eq!(ty_str("42"), "Natural");
        assert_eq!(ty_str("-3"), "Integer");
        assert_eq!(ty_str("3.14"), "Double");
        assert_eq!(ty_str("True"), "Bool");
        assert_eq!(ty_str("\"hi\""), "Text");
    }

    #[test]
    fn any_top_type() {
        let mut ctx = Context::new();
        crate::register_superset_builtins(&mut ctx);
        let ty = |s: &str| {
            let node = Parser::parse_source_with_ctx(s, &ctx).expect("parse failed");
            format!("{}", typecheck(&ctx, &node).expect("typecheck failed"))
        };
        let err = |s: &str| {
            let node = Parser::parse_source_with_ctx(s, &ctx).expect("parse failed");
            format!(
                "{}",
                typecheck(&ctx, &node).expect_err("expected type error")
            )
        };
        // `Any : Type`; every type is a subtype of it, so any value checks
        // against an `Any` annotation
        assert_eq!(ty("Any"), "Type");
        assert_eq!(ty("List Any"), "Type");
        assert_eq!(ty("Any/from Natural 1"), "Any");
        assert_eq!(
            ty("Any/to Natural (Any/from Natural 1)"),
            "Optional Natural"
        );
        // ...but `Any` is only a subtype of itself
        assert!(err("let x : Natural = Any/from Natural 1 in x")
            .contains("let value does not match annotation"));
    }

    #[test]
    fn universes() {
        assert_eq!(ty_str("Natural"), "Type");
        assert_eq!(ty_str("Type"), "Kind");
        assert_eq!(ty_str("Kind"), "Sort");
        assert!(err_str("Sort").contains("Sort"));
        // forall kind is codomain-driven (standard rule), not cmax:
        // codomain `List a : Type` makes the forall a Type
        assert_eq!(ty_str("forall (a : Type) -> List a"), "Type");
        assert_eq!(ty_str("forall (a : Type) -> Type"), "Kind");
        assert_eq!(ty_str("Kind -> Bool"), "Type");
        assert_eq!(ty_str("forall (x : Natural) -> Natural"), "Type");
    }

    #[test]
    fn lambda_and_application() {
        assert_eq!(
            ty_str("\\(x : Natural) -> x"),
            "forall (x : Natural) -> Natural"
        );
        assert_eq!(ty_str("(\\(x : Natural) -> x) 42"), "Natural");
        assert!(err_str("(\\(x : Natural) -> x) True").contains("mismatch"));
        // Lambda without annotation cannot be checked
        assert!(err_str("\\x -> x").contains("annotation"));
    }

    #[test]
    fn let_and_if() {
        assert_eq!(ty_str("let x = 1 in x + 1"), "Natural");
        assert!(err_str("let x = 1 in x && True").contains("expected"));
        assert_eq!(ty_str("if True then 1 else 2"), "Natural");
        assert!(err_str("if True then 1 else \"no\"").contains("different types"));
        assert!(err_str("if 1 then 2 else 3").contains("Bool"));
    }

    #[test]
    fn records() {
        assert_eq!(ty_str("{ a = 1, b = True }"), "{ a : Natural, b : Bool }");
        assert_eq!(ty_str("{ a = 1 } : { a : Natural }"), "{ a : Natural }");
        assert!(err_str("{ a = 1 } : { a : Bool }").contains("mismatch"));
        assert_eq!(ty_str("{ a = 1 }.a"), "Natural");
        assert!(err_str("{ a = 1 }.b").contains("no field"));
        assert_eq!(ty_str("{ x = 1 } with x = 2"), "{ x : Natural }");
    }

    #[test]
    fn record_operators() {
        assert_eq!(
            ty_str("{ a = 1 } ∧ { b = True }"),
            "{ a : Natural, b : Bool }"
        );
        assert_eq!(ty_str("{ a = 1 } // { a = True }"), "{ a : Bool }");
        assert!(err_str("{ a = 1 } ∧ 3").contains("non-record"));
    }

    #[test]
    fn lists_and_optionals() {
        assert_eq!(ty_str("[1, 2, 3]"), "List Natural");
        assert!(err_str("[1, True]").contains("different types"));
        assert_eq!(ty_str("[] : List Natural"), "List Natural");
        assert!(err_str("[]").contains("annotation"));
        assert_eq!(ty_str("Some 1"), "Optional Natural");
        assert_eq!(ty_str("None Natural"), "Optional Natural");
        assert_eq!(ty_str("[1, 2] # [3]"), "List Natural");
        assert!(err_str("[1] # [True]").contains("append"));
    }

    #[test]
    fn operators() {
        assert_eq!(ty_str("1 + 2"), "Natural");
        assert!(err_str("1 + True").contains("expected"));
        assert_eq!(ty_str("\"a\" ++ \"b\""), "Text");
        assert_eq!(ty_str("1 == 2"), "Bool");
        assert_eq!(ty_str("True && False"), "Bool");
        assert!(err_str("1 && True").contains("expected"));
    }

    #[test]
    fn builtins() {
        assert_eq!(ty_str("Natural/isZero"), "Natural -> Bool");
        assert_eq!(ty_str("Natural/isZero 0"), "Bool");
        assert!(err_str("Natural/isZero True").contains("mismatch"));
        assert_eq!(ty_str("List Natural"), "Type");
        assert!(ty_str("List/map").starts_with("forall (a : Type) -> forall (b : Type) ->"));
        assert!(ty_str("List/map").contains("List a"));
        assert!(ty_str("List/map").ends_with("List b"));
    }

    #[test]
    fn annotation_through_evaluation() {
        // Type equality survives normalization
        assert_eq!(ty_str("let T = Natural in 1 : T"), "Natural");
        assert_eq!(ty_str("(\\(a : Type) -> List a) Natural"), "Type");
        assert_eq!(
            ty_str("[1] : (\\(a : Type) -> List a) Natural"),
            "List Natural"
        );
    }

    #[test]
    fn unions_and_merge() {
        assert_eq!(ty_str("<Left : Natural | Right : Bool>"), "Type");
        // Union literal is typed as the full union type (`.Ctor` is a projection)
        assert_eq!(
            ty_str("<Left : Natural | Right : Bool>.Left 1"),
            "<Left : Natural | Right : Bool>"
        );
        // Constructor selected from the union type; the binder is named
        // after the alternative, as in the standard
        assert_eq!(
            ty_str("(<Left : Natural | Right : Bool>).Left"),
            "forall (Left : Natural) -> <Left : Natural | Right : Bool>"
        );
        // Bare alternative constructor is a value of the union type
        assert_eq!(ty_str("<a | b : Natural>.a"), "<a | b : Natural>");
        // Merge with annotation
        assert_eq!(
            ty_str(
                "merge { Left = \\(n : Natural) -> n, Right = \\(b : Bool) -> 1 } \
                 (<Left : Natural | Right : Bool>.Left 1) : Natural"
            ),
            "Natural"
        );
        // Merge without annotation (inferred from non-empty union)
        assert_eq!(
            ty_str(
                "merge { Left = \\(n : Natural) -> n, Right = \\(b : Bool) -> 1 } \
                 (<Left : Natural | Right : Bool>.Left 1)"
            ),
            "Natural"
        );
        assert!(err_str("merge { Left = 1 } (<Left : Natural>.Left 2)").contains("handler"));
    }

    #[test]
    fn tomap() {
        assert_eq!(
            ty_str("toMap { a = 1, b = 2 }"),
            "List { mapKey : Text, mapValue : Natural }"
        );
        assert!(err_str("toMap { a = 1, b = True }").contains("different types"));
    }

    #[test]
    fn unbound_variables() {
        assert!(err_str("x").contains("unbound"));
        assert!(err_str("\\(x : Natural) -> y").contains("unbound"));
    }

    #[test]
    fn assert_checks() {
        // `assert : e : T` has type `T`; `assert : a ≡ b` has type `a ≡ b`
        assert_eq!(ty_str("assert : 1 + 1 : Natural"), "Natural");
        assert_eq!(ty_str("assert : 1 ≡ 2 - 1"), "1 ≡ 2 - 1");
        assert!(err_str("assert : 1 : Bool").contains("assert failed"));
        assert!(err_str("assert : 1 ≡ True").contains("assert equivalence failed"));
    }

    #[test]
    fn forall_domain_through_alias() {
        assert_eq!(ty_str("let A = Type in forall (x : A) -> x"), "Type");
    }

    #[test]
    fn errors_carry_the_offending_span() {
        // the `if` branch mismatch points at the else branch, not at the `if`
        let err = check_str("let x = True\nin if x then 1 else \"no\"").unwrap_err();
        assert_eq!((err.sloc().line, err.sloc().col), (2, 21));
        // a bad condition points at the condition
        let err = check_str("let x = 1\nin if x then 1 else \"no\"").unwrap_err();
        assert_eq!((err.sloc().line, err.sloc().col), (2, 7));
        // an annotation mismatch points at the offending field of the
        // annotation, not at the record's `{`
        let err = check_str("{ a = 1 } : { a : Bool }").unwrap_err();
        assert_eq!((err.sloc().line, err.sloc().col), (1, 19));
        // a missing merge handler points at the handlers record
        let err = check_str(
            "merge { Left = \\(n : Natural) -> n } (<Left : Natural | Right : Bool>.Left 2)",
        )
        .unwrap_err();
        assert_eq!((err.sloc().line, err.sloc().col), (1, 7));
    }

    #[test]
    fn show_constructor() {
        assert_eq!(ty_str("showConstructor (<a>.a)"), "Text");
        assert_eq!(ty_str("showConstructor (<a : Natural>.a 1)"), "Text");
        assert_eq!(ty_str("showConstructor (Some 1)"), "Text");
        // every argument is inferred, not just the last one
        assert!(err_str("showConstructor y (<a>.a)").contains("unbound"));
        // over-application is rejected
        assert!(err_str("showConstructor (<a>.a) (<b>.b)").contains("mismatch"));
        assert!(err_str("showConstructor 1").contains("union or Optional"));
    }

    #[test]
    fn projections() {
        assert_eq!(ty_str("{ a = 1, b = True }.{ a }"), "{ a : Natural }");
        assert!(err_str("{ a = 1 }.{ b }").contains("no field"));
        assert!(err_str("{ a = 1 }.{ a, a }").contains("duplicate"));
        // projection by type: the record must have the selector's fields
        assert_eq!(
            ty_str("({ a = 1, b = 2 }.( { b : Natural } )).b + 1"),
            "Natural"
        );
        assert!(err_str("({ a = 1 }.( { b : Natural } )).b + 1").contains("missing record field"));
        assert!(err_str("({ a = 1 }.( { a : Bool } )).a").contains("projection field"));
        assert!(err_str("({ a = 1 }.( Natural ))").contains("non-record-type"));
    }

    #[test]
    fn field_modification() {
        assert_eq!(
            ty_str("{ a = { b = 1 } } with a.b = 2"),
            "{ a : { b : Natural } }"
        );
        assert_eq!(
            ty_str("{ a = 1 } with b.c.d = 2"),
            "{ a : Natural, b : { c : { d : Natural } } }"
        );
        assert_eq!(ty_str("Some 1 with ? = 2"), "Optional Natural");
        assert!(err_str("Some 1 with ? = True").contains("preserve"));
        assert!(err_str("1 with ? = 2").contains("non-Optional"));
        assert!(err_str("{ a = 1 } with a.b = 2").contains("non-record"));
    }

    #[test]
    fn text_and_equivalence() {
        assert_eq!(ty_str("\"a\" ++ \"b\""), "Text");
        assert_eq!(ty_str("\"a${\"b\"}c\""), "Text");
        assert!(err_str("\"a${1}b\"").contains("expected Text"));
        assert_eq!(ty_str("assert : 1 ≡ 1"), "1 ≡ 1");
        assert!(err_str("assert : 1 ≡ True").contains("equivalence"));
    }

    #[test]
    fn literal_types() {
        assert_eq!(ty_str("0x\"00\""), "Bytes");
        assert_eq!(ty_str("12:30:00"), "Time");
        assert_eq!(ty_str("2020-01-01"), "Date");
        assert_eq!(ty_str("+05:30"), "TimeZone");
        assert_eq!(
            ty_str("2020-01-01T00:00:00"),
            "{ date : Date, time : Time }"
        );
        assert_eq!(
            ty_str("2020-01-01T00:00:00+05:30"),
            "{ date : Date, time : Time, timeZone : TimeZone }"
        );
    }

    #[test]
    fn kind_annotations() {
        assert_eq!(ty_str("Kind : Sort"), "Sort");
        assert!(err_str("Type : Sort").contains("only `Kind`"));
        // `Some` needs a term whose type is a Type, not a Kind
        assert!(err_str("Some Natural").contains("Type"));
        // a union's kind is the cmax of its payload kinds
        assert_eq!(ty_str("<a : Type | b : Kind>"), "Sort");
    }

    #[test]
    fn empty_records_and_unions() {
        assert!(err_str("toMap {=}").contains("empty record"));
        assert_eq!(
            ty_str("toMap {=} : List { mapKey : Text, mapValue : Natural }"),
            "List { mapKey : Text, mapValue : Natural }"
        );
        assert!(err_str("\\(x : <>) -> merge {=} x").contains("empty union"));
        assert_eq!(
            ty_str("\\(x : <>) -> merge {=} x : Natural"),
            "forall (x : <>) -> Natural"
        );
    }

    #[test]
    fn duplicate_fields() {
        assert!(err_str("{ a : Natural, a : Bool }").contains("duplicate field"));
        assert!(err_str("<a : Natural | a : Bool>").contains("duplicate alternative"));
        assert!(err_str("{ a = 1 }.{ a, a }").contains("duplicate projection field"));
    }

    #[test]
    fn aliases_do_not_leak_out_of_infer() {
        assert_eq!(ty_str("let T = Natural in assert : 1 : T"), "Natural");
        assert_eq!(ty_str("let T = Natural in None T"), "Optional Natural");
        assert_eq!(ty_str("let T = Natural in 1 == (1 : T)"), "Bool");
        assert_eq!(ty_str("let T = { a : Natural } in { a = 1 }.a"), "Natural");
        assert_eq!(ty_str("let T = Natural in { a : T }"), "Type");
    }

    #[test]
    fn list_append_names_the_bad_operand() {
        assert!(err_str("[1] # 2").contains("non-list: Natural"));
        assert!(err_str("1 # [2]").contains("non-list: Natural"));
        assert_eq!(ty_str("[1] # [2]"), "List Natural");
    }

    #[test]
    fn union_width_subtyping() {
        assert_eq!(ty_str("(<a>.a) : <a | b>"), "<a | b>");
        assert!(err_str("(<a>.a) : <b>").contains("mismatch"));
    }

    #[test]
    fn unresolved_import_reaches_the_typechecker() {
        assert!(err_str("./missing.dhall").contains("unresolved import"));
    }
}
