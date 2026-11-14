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

use hashbrown::HashMap;

use crate::ast::{Expr, Var, VarDef};
use crate::eval::{alpha_eq, judgmental_eq, normalize, shift, subst};
use crate::Context;
use crate::{Error, SLoc};

/// Universe ranks for `cmax`: `Type` < `Kind` < `Sort`
const RANK_TYPE: u8 = 0;
const RANK_KIND: u8 = 1;
const RANK_SORT: u8 = 2;

/// Builtin type-former / constant names referenced in several rules below
const BUILTIN_LIST: &str = "List";
const BUILTIN_OPTIONAL: &str = "Optional";
const BUILTIN_NONE: &str = "None";
const SHOW_CONSTRUCTOR: &str = "showConstructor";
/// Field names of the `toMap` result entry type
const MAP_KEY_FIELD: &str = "mapKey";
const MAP_VALUE_FIELD: &str = "mapValue";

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

pub struct TypeChecker<'a> {
    ctx: &'a Context,
    /// Memoized alias resolutions, keyed by binder identity, so resolving
    /// `Var` -> def.value is O(1) after the first time
    alias_cache: core::cell::RefCell<HashMap<usize, Rc<Expr>>>,
    /// Normalized builtin signatures, keyed by builtin name: a signature is a
    /// constant, so it is normalized once per check rather than once per
    /// occurrence of the builtin.
    builtin_cache: core::cell::RefCell<HashMap<String, Rc<Expr>>>,
}

impl<'a> TypeChecker<'a> {
    pub fn new(ctx: &'a Context) -> Self {
        Self {
            ctx,
            alias_cache: core::cell::RefCell::new(HashMap::new()),
            builtin_cache: core::cell::RefCell::new(HashMap::new()),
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
            Expr::Natural { value: _, .. } => Ok(t(
                Expr::NaturalType {
                    sloc: SLoc::unknown(),
                },
                &sloc,
            )),
            Expr::Integer { value: _, .. } => Ok(t(
                Expr::IntegerType {
                    sloc: SLoc::unknown(),
                },
                &sloc,
            )),
            Expr::Double { value: _, .. } => Ok(t(
                Expr::DoubleType {
                    sloc: SLoc::unknown(),
                },
                &sloc,
            )),
            Expr::Bool { value: _, .. } => Ok(t(
                Expr::BoolType {
                    sloc: SLoc::unknown(),
                },
                &sloc,
            )),
            Expr::Text { value: _, .. } => Ok(t(
                Expr::TextType {
                    sloc: SLoc::unknown(),
                },
                &sloc,
            )),
            Expr::Bytes { value: _, .. } => Ok(t(
                Expr::BytesType {
                    sloc: SLoc::unknown(),
                },
                &sloc,
            )),
            // Parser never produces Map values (only `Map/*` builtins during
            // normalization); if one reaches the typechecker it is internal
            Expr::Map { map: _, .. } => Err(Error::TypeError(
                sloc.clone(),
                "internal: Map value reached the typechecker".to_string(),
            )),
            Expr::TimeLit { value: _, .. } => Ok(t(
                Expr::TimeType {
                    sloc: SLoc::unknown(),
                },
                &sloc,
            )),
            Expr::DateLit { value: _, .. } => Ok(t(
                Expr::DateType {
                    sloc: SLoc::unknown(),
                },
                &sloc,
            )),
            Expr::TimeZoneLit { value: _, .. } => Ok(t(
                Expr::TimeZoneType {
                    sloc: SLoc::unknown(),
                },
                &sloc,
            )),
            Expr::DateTimeLit { value: raw, .. } => {
                // a date-time literal's type is the record type of its parts
                let has_tz = raw
                    .char_indices()
                    .skip(10) // past `YYYY-MM-DD`
                    .any(|(_, c)| c == '+' || c == '-');
                let mut fields: Vec<(Rc<str>, Rc<Expr>)> = vec![
                    (
                        Rc::from("date"),
                        Rc::new(Expr::DateType { sloc: sloc.clone() }),
                    ),
                    (
                        Rc::from("time"),
                        Rc::new(Expr::TimeType { sloc: sloc.clone() }),
                    ),
                ];
                if has_tz {
                    fields.push((
                        Rc::from("timeZone"),
                        Rc::new(Expr::TimeZoneType { sloc: sloc.clone() }),
                    ));
                }
                Ok(t(
                    Expr::RecordType {
                        fields: fields,
                        sloc: SLoc::unknown(),
                    },
                    &sloc,
                ))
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
            | Expr::TimeZoneType { .. } => Ok(t(
                Expr::TypeType {
                    sloc: SLoc::unknown(),
                },
                &sloc,
            )),
            Expr::TypeType { .. } => Ok(t(
                Expr::KindType {
                    sloc: SLoc::unknown(),
                },
                &sloc,
            )),
            Expr::KindType { .. } => Ok(t(
                Expr::SortType {
                    sloc: SLoc::unknown(),
                },
                &sloc,
            )),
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
                let annot_n = normalize(self.ctx, &self.resolve_aliases(annot));
                *binder.ty.borrow_mut() = Some(annot_n.clone());
                let body_ty = self.infer(body)?;
                let binder2 = Rc::new(VarDef {
                    name: binder.name.clone(),
                    sloc: binder.sloc.clone(),
                    declared_type: Some(annot_n),
                    value: None,
                    ty: core::cell::RefCell::new(None),
                });
                Ok(t(
                    Expr::Forall {
                        binder: binder2,
                        body: body_ty.clone(),
                        sloc: SLoc::unknown(),
                    },
                    &sloc,
                ))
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
                // `showConstructor e` has type `Text` when `e` is a union or
                // Optional value (special rule — no forall signature fits)
                if matches!(&head, Expr::Builtin { name: b, .. } if b.as_ref() == SHOW_CONSTRUCTOR)
                    // a bound `showConstructor` shadows the builtin
                    || matches!(&head, Expr::Var { var: v, .. } if v.def.is_none() && v.name.as_ref() == SHOW_CONSTRUCTOR)
                {
                    let arg = args.last().ok_or_else(|| {
                        Error::TypeError(
                            sloc.clone(),
                            "showConstructor: missing argument".to_string(),
                        )
                    })?;
                    let arg_ty = self.infer(arg)?;
                    let arg_ty = normalize(self.ctx, &arg_ty);
                    return match &*arg_ty {
                        Expr::UnionType { alts: _, .. }
                        | Expr::OptionalType { elem_type: _, .. } => Ok(t(
                            Expr::TextType {
                                sloc: SLoc::unknown(),
                            },
                            &sloc,
                        )),
                        other => Err(Error::TypeError(
                            arg.sloc().clone(),
                            format!(
                                "{} expects a union or Optional, found {}",
                                SHOW_CONSTRUCTOR,
                                func_ty_expr(other)
                            ),
                        )),
                    };
                }
                let mut func_ty = self.infer(head)?;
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
                            func_ty = Rc::new(crate::eval::relink(&subst(body, &binder.name, arg)));
                        }
                        other => {
                            return Err(Error::TypeError(
                                head.sloc().clone(),
                                format!(
                                    "cannot apply non-function of type {}",
                                    func_ty_expr(other)
                                ),
                            ))
                        }
                    }
                }
                Ok(func_ty)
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
                        return Err(Error::TypeError(
                            binder.sloc.clone(),
                            format!(
                                "let value does not match annotation: {}",
                                self.mismatch_detail(&value_ty, annot)
                            ),
                        ));
                    }
                }
                *binder.ty.borrow_mut() = Some(value_ty.clone());
                // Lets are transparent: infer the body in place. Var.def
                // pointers (fixed by the relink in `typecheck`) resolve to this
                // binder, whose ty we just cached — substituting the value into
                // the body instead would make every later pass re-walk all
                // occurrences and blow up quadratically in let depth.
                // No normalize before infer: evaluating first would collapse
                // e.g. record projections and lose the selector's type.
                self.infer(body)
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
                        sloc,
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
                if matches!(
                    &*normalize(self.ctx, type_annotation),
                    Expr::SortType { .. }
                ) {
                    // only `Kind` has type `Sort`
                    let expr_ty = self.infer(expr)?;
                    if !matches!(&*normalize(self.ctx, &expr_ty), Expr::SortType { .. }) {
                        return Err(Error::TypeError(
                            sloc,
                            "only `Kind` can be annotated with `Sort`".to_string(),
                        ));
                    }
                    return Ok(t(
                        Expr::SortType {
                            sloc: SLoc::unknown(),
                        },
                        &sloc,
                    ));
                }
                self.check_is_type(type_annotation)?;
                let expr_ty = self.infer(expr)?;
                if !self.is_subtype(&expr_ty, type_annotation) {
                    return Err(Error::TypeError(
                        sloc,
                        format!(
                            "annotation mismatch: {}",
                            self.mismatch_detail(&expr_ty, type_annotation)
                        ),
                    ));
                }
                // resolve let-aliases so `1 : T` has type `Natural`, not `T`
                Ok(normalize(self.ctx, &self.resolve_aliases(type_annotation)))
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
                let annot_n = normalize(self.ctx, annot);
                *binder.ty.borrow_mut() = Some(annot_n);
                let cod_universe = self.universe_of(body)?;
                // Standard kinding: a forall has kind Type if its codomain
                // has kind Type, Kind if the codomain has kind Kind, else Sort
                // (the domain's universe does not participate)
                let kind = match &cod_universe {
                    Expr::TypeType { .. } => Expr::TypeType {
                        sloc: SLoc::unknown(),
                    },
                    Expr::KindType { .. } => Expr::KindType {
                        sloc: SLoc::unknown(),
                    },
                    _ => Expr::SortType {
                        sloc: SLoc::unknown(),
                    },
                };
                Ok(t(kind, &sloc))
            }

            // --- Records ---
            Expr::Record { fields, .. } => {
                let mut out: Vec<(Rc<str>, Rc<Expr>)> = Vec::with_capacity(fields.len());
                for (name, value) in fields {
                    let vt = self.infer(value)?;
                    match out.iter_mut().find(|(k, _)| k.as_ref() == name.as_ref()) {
                        // Duplicate key (e.g. from dotted fields): the standard
                        // desugars `{ x = a, x = b }` to `{ x = a ∧ b }`, so the
                        // two field types have to combine as record types — `∧`
                        // rejects non-records and colliding fields
                        Some(entry) => {
                            let combined = combine_record_types(
                                &normalize(self.ctx, &entry.1),
                                &normalize(self.ctx, &vt),
                            )
                            .ok_or_else(|| {
                                Error::TypeError(
                                    sloc.clone(),
                                    format!(
                                        "duplicate field `{}` does not combine: {} ∧ {}",
                                        name, entry.1, vt
                                    ),
                                )
                            })?;
                            entry.1 = Rc::new(Expr::RecordType {
                                fields: combined,
                                sloc: SLoc::unknown(),
                            });
                        }
                        None => out.push((name.clone(), vt)),
                    }
                }
                Ok(t(
                    Expr::RecordType {
                        fields: out,
                        sloc: SLoc::unknown(),
                    },
                    &sloc,
                ))
            }
            Expr::EmptyRecord { .. } => Ok(t(
                Expr::RecordType {
                    fields: Vec::new(),
                    sloc: SLoc::unknown(),
                },
                &sloc,
            )),
            Expr::RecordType { fields, .. } => {
                // "If a record type has duplicate fields then it is a type error."
                if let Some(dup) = first_duplicate(fields.iter().map(|(k, _)| k)) {
                    return Err(Error::TypeError(
                        sloc.clone(),
                        format!("record type has duplicate field `{}`", dup),
                    ));
                }
                let kind = self.kind_of_record_fields(fields)?;
                Ok(t(kind, &sloc))
            }

            // --- Lists / Optionals (normalized type formers: `List T` /
            // `Optional T` evaluate to these, and let-inlining normalizes
            // record-type fields before inference, so both forms occur) ---
            Expr::ListType { elem_type: ty, .. } | Expr::OptionalType { elem_type: ty, .. } => {
                let kind = self.universe_of(ty)?;
                Ok(t(kind, &sloc))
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
                let mut kind = Expr::TypeType {
                    sloc: SLoc::unknown(),
                };
                for (_, payload) in variants {
                    if let Some(payload) = payload {
                        kind = cmax(&kind, &self.universe_of(payload)?);
                    }
                }
                Ok(t(kind, &sloc))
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
                        Ok(t(
                            Expr::UnionType {
                                alts: out,
                                sloc: SLoc::unknown(),
                            },
                            &sloc,
                        ))
                    }
                    (None, Some((_, None))) => Ok(ut),
                    (None, Some((_, Some(_)))) => Ok(ut),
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
                let record_ty = normalize(self.ctx, &self.resolve_aliases(&record_ty));
                // Field selection on a union TYPE yields the constructor
                // (the record itself normalizes to a UnionType, of type Type)
                let union_type_expr: Option<Rc<Expr>> = match &*record_ty {
                    Expr::UnionType { alts: _, .. } => Some(record_ty.clone()),
                    _ => {
                        let record_n = normalize(self.ctx, &self.resolve_aliases(record));
                        match &*record_n {
                            Expr::UnionType { alts: _, .. } => Some(record_n),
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
                            Ok(t(
                                Expr::Forall {
                                    binder,
                                    body: Rc::new(shift(&union_ty, 1, field)),
                                    sloc: SLoc::unknown(),
                                },
                                &sloc,
                            ))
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
                        format!("field access on non-record of type {}", func_ty_expr(other)),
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
                let record_ty = self.infer(record)?;
                let record_ty = normalize(self.ctx, &record_ty);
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
                        Ok(t(
                            Expr::RecordType {
                                fields: out,
                                sloc: SLoc::unknown(),
                            },
                            &sloc,
                        ))
                    }
                    other => Err(Error::TypeError(
                        sloc,
                        format!("projection on non-record of type {}", func_ty_expr(other)),
                    )),
                }
            }
            Expr::ProjectByType {
                record, selector, ..
            } => {
                // the result type is the selector's (normalized) record type
                let _ = self.infer(record)?;
                let s = normalize(self.ctx, &self.resolve_aliases(selector));
                match &*s {
                    Expr::RecordType { fields: _, .. } => Ok(s),
                    other => Err(Error::TypeError(
                        sloc,
                        format!("projection by non-record-type {}", func_ty_expr(other)),
                    )),
                }
            }

            // --- with ---
            Expr::FieldModification {
                record,
                path,
                value,
                ..
            } => {
                let record_ty = self.infer(record)?;
                let record_ty = normalize(self.ctx, &record_ty);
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
                Ok(self.list_of(&elem_ty, &sloc))
            }
            Expr::EmptyList {
                elem_type: annot, ..
            } => {
                let annot_n = normalize(self.ctx, &self.resolve_aliases(annot));
                match &*annot_n {
                    Expr::ListType { elem_type: _, .. } => Ok(annot_n),
                    Expr::App { func, .. } if matches!(&**func, Expr::Builtin { name: b, .. } if b.as_ref() == BUILTIN_LIST) => {
                        Ok(annot_n)
                    }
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
                Ok(self.optional_of(&ty, &sloc))
            }
            Expr::OptionalNone { elem_type: ty, .. } => {
                self.check_is_type(ty)?;
                Ok(self.optional_of(&Rc::new(normalize(self.ctx, ty)), &sloc))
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
            } => self.both_natural(
                a,
                b,
                &Expr::NaturalType {
                    sloc: SLoc::unknown(),
                },
            ),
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
            } => self.both_natural(
                a,
                b,
                &Expr::BoolType {
                    sloc: SLoc::unknown(),
                },
            ),
            Expr::And {
                left: a, right: b, ..
            }
            | Expr::Or {
                left: a, right: b, ..
            } => self.both(
                a,
                b,
                &Expr::BoolType {
                    sloc: SLoc::unknown(),
                },
                &Expr::BoolType {
                    sloc: SLoc::unknown(),
                },
            ),
            Expr::Not { operand: a, .. } => {
                let ty = self.infer(a)?;
                expect(
                    self.ctx,
                    &ty,
                    &Expr::BoolType {
                        sloc: SLoc::unknown(),
                    },
                    a,
                )?;
                Ok(t(
                    Expr::BoolType {
                        sloc: SLoc::unknown(),
                    },
                    &sloc,
                ))
            }
            Expr::Equal {
                left: a, right: b, ..
            }
            | Expr::NotEqual {
                left: a, right: b, ..
            } => {
                let at = self.infer(a)?;
                let bt = self.infer(b)?;
                if !judgmental_eq(self.ctx, &at, &bt) {
                    return Err(Error::TypeError(
                        sloc.clone(),
                        format!("comparison of different types: {} vs {}", at, bt),
                    ));
                }
                Ok(t(
                    Expr::BoolType {
                        sloc: SLoc::unknown(),
                    },
                    &sloc,
                ))
            }
            Expr::TextConcat {
                left: a, right: b, ..
            } => self.both(
                a,
                b,
                &Expr::TextType {
                    sloc: SLoc::unknown(),
                },
                &Expr::TextType {
                    sloc: SLoc::unknown(),
                },
            ),

            Expr::ListAppend { list, element, .. } => {
                let lt = self.infer(list)?;
                let rt = self.infer(element)?;
                let lt_n = normalize(self.ctx, &lt);
                let rt_n = normalize(self.ctx, &rt);
                match (list_elem(&lt_n), list_elem(&rt_n)) {
                    (Some(le), Some(re)) => {
                        if judgmental_eq(self.ctx, &le, &re) {
                            Ok(lt_n)
                        } else {
                            Err(Error::TypeError(
                                sloc,
                                format!("list append of different element types: {} vs {}", lt, rt),
                            ))
                        }
                    }
                    _ => Err(Error::TypeError(
                        sloc,
                        format!("list append on non-list: {}", lt),
                    )),
                }
            }

            // --- Record operators ---
            Expr::Combine { left, right, .. } | Expr::CombineTypes { left, right, .. } => {
                // Type-level: both operands normalize to record types themselves
                let l = normalize(self.ctx, left);
                let r = normalize(self.ctx, right);
                if matches!(&*l, Expr::RecordType { fields: _, .. })
                    && matches!(&*r, Expr::RecordType { fields: _, .. })
                {
                    let combined = combine_record_types(&l, &r).ok_or_else(|| {
                        Error::TypeError(
                            sloc.clone(),
                            format!("combine of non-record types: {} ∧ {}", l, r),
                        )
                    })?;
                    let kind = self.kind_of_record_fields(&combined)?;
                    return Ok(t(kind, &sloc));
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
                Ok(t(
                    Expr::RecordType {
                        fields: combined,
                        sloc: SLoc::unknown(),
                    },
                    &sloc,
                ))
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
                Ok(t(
                    Expr::RecordType {
                        fields: merged,
                        sloc: SLoc::unknown(),
                    },
                    &sloc,
                ))
            }

            // --- merge ---
            Expr::Merge {
                handlers,
                union,
                annot,
                ..
            } => {
                let union_ty = self.infer(union)?;
                let union_ty = normalize(self.ctx, &self.resolve_aliases(&union_ty));
                // `Optional a` merges like the union `< None | Some : a >`
                let opt_variants;
                let variants: &[(Rc<str>, Option<Rc<Expr>>)] = match &*union_ty {
                    Expr::UnionType { alts: variants, .. } => variants.as_slice(),
                    Expr::OptionalType { elem_type: a, .. } => {
                        opt_variants = vec![
                            (Rc::from(BUILTIN_NONE), None),
                            (Rc::from("Some"), Some(a.clone())),
                        ];
                        &opt_variants
                    }
                    other => {
                        return Err(Error::TypeError(
                            union.sloc().clone(),
                            format!(
                                "merge expects a union-typed argument, found {}",
                                func_ty_expr(other)
                            ),
                        ))
                    }
                };
                let handler_ty = self.infer(handlers)?;
                let handler_ty = normalize(self.ctx, &self.resolve_aliases(&handler_ty));
                let hfields = match &*handler_ty {
                    Expr::RecordType { fields, .. } => fields.clone(),
                    other => {
                        return Err(Error::TypeError(
                            handlers.sloc().clone(),
                            format!(
                                "merge handlers must be a record, found {}",
                                func_ty_expr(other)
                            ),
                        ))
                    }
                };

                let mut result: Option<Rc<Expr>> = None;
                for (name, payload) in variants {
                    let handler = hfields.iter().find(|(k, _)| k == name).ok_or_else(|| {
                        Error::TypeError(
                            sloc.clone(),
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
                                    if !judgmental_eq(self.ctx, dom, payload) {
                                        return Err(Error::TypeError(
                                            sloc.clone(),
                                            format!(
                                                "handler `{}` expects {}, alternative carries {}",
                                                name, dom, payload
                                            ),
                                        ));
                                    }
                                    body.clone()
                                }
                                other => {
                                    return Err(Error::TypeError(
                                        sloc.clone(),
                                        format!(
                                            "handler `{}` must be a function, found {}",
                                            name,
                                            func_ty_expr(other)
                                        ),
                                    ))
                                }
                            }
                        }
                    };
                    if let Some(prev) = &result {
                        if !judgmental_eq(self.ctx, prev, &expected) {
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
                        Ok(normalize(self.ctx, &self.resolve_aliases(a)))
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
                let record_ty = self.infer(record)?;
                let record_ty = normalize(self.ctx, &record_ty);
                let fields = match &*record_ty {
                    Expr::RecordType { fields, .. } => fields,
                    other => {
                        return Err(Error::TypeError(
                            record.sloc().clone(),
                            format!("toMap expects a record, found {}", func_ty_expr(other)),
                        ))
                    }
                };
                let mut value_ty: Option<Rc<Expr>> = None;
                for (_, ty) in fields {
                    if let Some(prev) = &value_ty {
                        if !judgmental_eq(self.ctx, prev, ty) {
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
                                Ok(normalize(self.ctx, a))
                            }
                            None => Err(Error::TypeError(
                                sloc.clone(),
                                "cannot infer toMap of an empty record; add an annotation"
                                    .to_string(),
                            )),
                        };
                    }
                };
                let entry = t(
                    Expr::RecordType {
                        fields: vec![
                            (
                                Rc::from(MAP_KEY_FIELD),
                                Rc::new(Expr::TextType {
                                    sloc: SLoc::unknown(),
                                }),
                            ),
                            (Rc::from(MAP_VALUE_FIELD), value_ty.clone()),
                        ],
                        sloc: SLoc::unknown(),
                    },
                    &sloc,
                );
                let result = self.list_of(&entry, &sloc);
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
                Ok(type_annotation.clone())
            }
            Expr::AssertEquiv { left, right, .. } => {
                let lt = self.infer(left)?;
                let rt = self.infer(right)?;
                if !judgmental_eq(self.ctx, &lt, &rt) {
                    return Err(Error::TypeError(
                        sloc,
                        format!(
                            "assert equivalence failed: {} has type {}, {} has type {}",
                            left, lt, right, rt
                        ),
                    ));
                }
                // `assert : a ≡ b` has type `a ≡ b`
                Ok(t(
                    Expr::TypeEquiv {
                        left: left.clone(),
                        right: right.clone(),
                        sloc: SLoc::unknown(),
                    },
                    &sloc,
                ))
            }

            // Interpolated text: all embedded expressions must be Text
            Expr::InterpolatedText { parts, .. } => {
                for part in parts {
                    if let crate::ast::InterpolationPart::Expr(e) = part {
                        let ty = self.infer(e)?;
                        expect(
                            self.ctx,
                            &ty,
                            &Expr::TextType {
                                sloc: SLoc::unknown(),
                            },
                            e,
                        )?;
                    }
                }
                Ok(t(
                    Expr::TextType {
                        sloc: SLoc::unknown(),
                    },
                    &sloc,
                ))
            }

            // --- Unresolved imports (resolve_imports must run first) ---
            Expr::Import { import: _, .. } | Expr::ImportAlt { .. } => Err(Error::TypeError(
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
                if !judgmental_eq(self.ctx, &lt, &rt) {
                    return Err(Error::TypeError(
                        sloc,
                        format!("equivalence type mismatch: {} vs {}", lt, rt),
                    ));
                }
                Ok(t(
                    Expr::TypeType {
                        sloc: SLoc::unknown(),
                    },
                    &sloc,
                ))
            }
            // `ListType`/`OptionalType` are handled above; only the deferred
            // `TypeApp` shape remains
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
                return Ok(cached.clone());
            }
            if let Some(annot) = &def.declared_type {
                return Ok(normalize(self.ctx, annot));
            }
            return Err(Error::TypeError(
                sloc.clone(),
                format!("unbound variable: {}", v.name),
            ));
        }
        // Free variable: resolve to type constant or builtin
        match v.name.as_ref() {
            "Natural" | "Integer" | "Double" | "Bool" | "Text" | "Bytes" | "Time" | "Date"
            | "TimeZone" => Ok(t(
                Expr::TypeType {
                    sloc: SLoc::unknown(),
                },
                sloc,
            )),
            "NaN" => Ok(t(
                Expr::DoubleType {
                    sloc: SLoc::unknown(),
                },
                sloc,
            )),
            "Type" => Ok(t(
                Expr::KindType {
                    sloc: SLoc::unknown(),
                },
                sloc,
            )),
            "Kind" => Ok(t(
                Expr::SortType {
                    sloc: SLoc::unknown(),
                },
                sloc,
            )),
            "Sort" => Err(Error::TypeError(
                sloc.clone(),
                "Sort is not typeable".to_string(),
            )),
            name if self.ctx.is_builtin_name(name) => self.builtin_type(name, sloc),
            name => Err(Error::TypeError(
                sloc.clone(),
                format!("unbound variable: {}", name),
            )),
        }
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
                format!(
                    "expected a type, found a term of type {}",
                    func_ty_expr(other)
                ),
            )),
        }
    }

    fn check_is_type(&self, node: &Expr) -> Result<(), Error> {
        self.universe_of(node).map(|_| ())
    }

    /// Kind of a record type: the cmax of its field kinds
    fn kind_of_record_fields(&self, fields: &[(Rc<str>, Rc<Expr>)]) -> Result<Expr, Error> {
        let mut kind = Expr::TypeType {
            sloc: SLoc::unknown(),
        };
        for (_, ty) in fields {
            kind = cmax(&kind, &self.universe_of(ty)?);
        }
        Ok(kind)
    }

    /// Resolve `Var` nodes whose binder carries a let value (`let T = Natural
    /// in 1 : T`) to that value, so subtype checks see through aliases
    fn resolve_aliases(&self, node: &Rc<Expr>) -> Rc<Expr> {
        fn go<'a>(tc: &'a TypeChecker, node: &Rc<Expr>) -> Rc<Expr> {
            if let Expr::Var { var: v, .. } = &**node {
                if let Some(def) = &v.def {
                    if let Some(val) = &def.value {
                        // binder.value may still hold unresolved imports
                        // (the parser sets it before resolve_imports runs);
                        // resolve, then substitute transitively and normalize
                        // so field projections on the value actually fire.
                        // Memoized per binder: the value subtree can be large.
                        let key = Rc::as_ptr(def) as usize;
                        if let Some(cached) = tc.alias_cache.borrow().get(&key) {
                            return Rc::clone(cached);
                        }
                        let resolved = tc
                            .ctx
                            .resolve_imports(val)
                            .unwrap_or_else(|_| Rc::clone(val));
                        let r = normalize(tc.ctx, &go(tc, &normalize(tc.ctx, &resolved)));
                        tc.alias_cache.borrow_mut().insert(key, Rc::clone(&r));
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
                _ => match crate::eval::map_children(&**node, &mut |c| go(tc, c)) {
                    Some(e) => Rc::new(e.with_sloc(node.sloc().clone())),
                    None => Rc::clone(node),
                },
            }
        }
        go(self, node)
    }

    /// Judgmental equality with let-alias resolution on both sides
    fn eq_types(&self, a: &Rc<Expr>, b: &Rc<Expr>) -> bool {
        // both sides are normalized here, so alpha-equivalence is the whole
        // test: `judgmental_eq` would normalize them a second time
        alpha_eq(
            &normalize(self.ctx, &self.resolve_aliases(a)),
            &normalize(self.ctx, &self.resolve_aliases(b)),
        )
    }

    /// Subtype check with union width subtyping: `< A : T >` <: `< A : T | B : U >`
    fn is_subtype(&self, sub: &Rc<Expr>, sup: &Rc<Expr>) -> bool {
        let s = normalize(self.ctx, &self.resolve_aliases(sub));
        let p = normalize(self.ctx, &self.resolve_aliases(sup));
        self.subtype_of(&s, &p)
    }

    /// Why `found` fails to be a subtype of `expected`, for an error message.
    ///
    /// Printing both types in full is useless on a real config: a `let cfg :
    /// Schema = ...` mismatch dumps two multi-kilobyte record types and the
    /// one field that differs is invisible. When both sides are records,
    /// report the first field path that disagrees instead.
    fn mismatch_detail(&self, found: &Rc<Expr>, expected: &Rc<Expr>) -> String {
        let f = normalize(self.ctx, &self.resolve_aliases(found));
        let e = normalize(self.ctx, &self.resolve_aliases(expected));
        match self.subtype_diff(&f, &e, "") {
            Some(detail) => detail,
            None => format!("expected {}, found {}", expected, found),
        }
    }

    /// First field path where `sub` stops being a subtype of `sup`, with the
    /// two types at that point. `None` when they agree, or when the top level
    /// is not a record (the caller then prints both types in full).
    fn subtype_diff(&self, sub: &Expr, sup: &Expr, path: &str) -> Option<String> {
        let (Expr::RecordType { fields: sf, .. }, Expr::RecordType { fields: pf, .. }) =
            (&sub, &sup)
        else {
            return if path.is_empty() || self.subtype_of(sub, sup) {
                None
            } else {
                Some(format!("{}: expected {}, found {}", path, sup, sub))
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
                None => return Some(format!("{}: field is missing from the annotation", p)),
            }
        }
        None
    }

    /// `is_subtype` on two already-normal types: the recursive cases stay
    /// inside the normalized trees, so nothing here needs normalizing again.
    fn subtype_of(&self, s: &Expr, p: &Expr) -> bool {
        match (&*s, &*p) {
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
                            format!("with on non-record of type {}", func_ty_expr(other)),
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
                            self.with_on_type(
                                &Expr::RecordType {
                                    fields: Vec::new(),
                                    sloc: SLoc::unknown(),
                                },
                                rest,
                                value_ty,
                                sloc,
                            )?
                        };
                        fields.push((field.clone(), Rc::new(base)));
                        fields.sort_by(|a, b| a.0.cmp(&b.0));
                    }
                }
                Ok(Expr::RecordType {
                    fields: fields,
                    sloc: sloc.clone(),
                })
            }
            PathComponent::DescendOptional => {
                let elem = match &record_ty {
                    Expr::OptionalType { elem_type: arg, .. } => Rc::clone(arg),
                    Expr::App { func, arg, .. } if matches!(&**func, Expr::Builtin { name: b, .. } if b.as_ref() == BUILTIN_OPTIONAL) => {
                        Rc::clone(arg)
                    }
                    other => {
                        return Err(Error::TypeError(
                            sloc.clone(),
                            format!("with ? on non-Optional of type {}", func_ty_expr(other)),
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
                Ok((*self.optional_of(&elem, sloc)).clone())
            }
        }
    }

    fn list_of(&self, elem: &Expr, sloc: &SLoc) -> Rc<Expr> {
        t(
            Expr::App {
                func: Rc::new(Expr::Builtin {
                    name: Rc::from(BUILTIN_LIST),
                    sloc: SLoc::unknown(),
                }),
                arg: Rc::new(elem.clone()),
                sloc: SLoc::unknown(),
            },
            sloc,
        )
    }

    fn optional_of(&self, elem: &Expr, sloc: &SLoc) -> Rc<Expr> {
        t(
            Expr::App {
                func: Rc::new(Expr::Builtin {
                    name: Rc::from(BUILTIN_OPTIONAL),
                    sloc: SLoc::unknown(),
                }),
                arg: Rc::new(elem.clone()),
                sloc: SLoc::unknown(),
            },
            sloc,
        )
    }

    fn both_natural(&self, a: &Expr, b: &Expr, result: &Expr) -> Result<Rc<Expr>, Error> {
        let at = self.infer(a)?;
        expect(
            self.ctx,
            &at,
            &Expr::NaturalType {
                sloc: SLoc::unknown(),
            },
            a,
        )?;
        let bt = self.infer(b)?;
        expect(
            self.ctx,
            &bt,
            &Expr::NaturalType {
                sloc: SLoc::unknown(),
            },
            b,
        )?;
        Ok(t(result.clone(), &a.sloc()))
    }

    /// Both operands must have type `expected`; the result has type `result`
    fn both(&self, a: &Expr, b: &Expr, expected: &Expr, result: &Expr) -> Result<Rc<Expr>, Error> {
        let at = self.infer(a)?;
        expect(self.ctx, &at, expected, a)?;
        let bt = self.infer(b)?;
        expect(self.ctx, &bt, expected, b)?;
        Ok(t(result.clone(), &a.sloc()))
    }
}

/// Build a type node with an unknown location (types are location-free)
fn t(expr: Expr, _sloc: &SLoc) -> Rc<Expr> {
    Rc::new(expr)
}

fn missing_annotation(what: &str, sloc: &SLoc) -> Error {
    Error::TypeError(sloc.clone(), format!("{} requires a type annotation", what))
}

fn expect(ctx: &Context, actual: &Rc<Expr>, expected: &Expr, node: &Expr) -> Result<(), Error> {
    if judgmental_eq(
        ctx,
        actual,
        &Rc::new(expected.clone().with_sloc(SLoc::unknown())),
    ) {
        Ok(())
    } else {
        Err(Error::TypeError(
            node.sloc().clone(),
            format!("expected {}, found {}", expected, actual),
        ))
    }
}

/// Element type of a normalized `List T` type
fn list_elem(list_ty: &Expr) -> Option<Rc<Expr>> {
    match &list_ty {
        Expr::ListType { elem_type: arg, .. } => Some(arg.clone()),
        Expr::App { func, arg, .. } => match &**func {
            Expr::Builtin { name: b, .. } if b.as_ref() == BUILTIN_LIST => Some(arg.clone()),
            _ => None,
        },
        _ => None,
    }
}

/// Fields of a record type, if `n` is one
fn record_type_fields(n: &Expr) -> Option<Vec<(Rc<str>, Rc<Expr>)>> {
    match &n {
        Expr::RecordType { fields: f, .. } => Some(f.clone()),
        _ => None,
    }
}

/// Combine two record types recursively (used by `∧` and `⩓` on types)
fn combine_record_types(a: &Expr, b: &Expr) -> Option<Vec<(Rc<str>, Rc<Expr>)>> {
    crate::eval::merge_fields(
        record_type_fields(a)?,
        record_type_fields(b)?,
        &mut |av, bv| {
            combine_record_types(av, bv).map(|m| {
                Rc::new(Expr::RecordType {
                    fields: m,
                    sloc: SLoc::unknown(),
                })
            })
        },
    )
}

/// Right-biased shallow merge of two record types (`//`)
fn prefer_record_types(a: &Expr, b: &Expr) -> Option<Vec<(Rc<str>, Rc<Expr>)>> {
    crate::eval::merge_fields(
        record_type_fields(a)?,
        record_type_fields(b)?,
        &mut |_, bv| Some(Rc::new(bv.clone())),
    )
}

/// The first key that appears more than once, if any. The standard makes
/// duplicate record-type fields, duplicate union alternatives and duplicate
/// projection labels type errors.
fn first_duplicate<'a, I: Iterator<Item = &'a Rc<str>>>(keys: I) -> Option<&'a Rc<str>> {
    let mut seen: Vec<&Rc<str>> = Vec::new();
    for k in keys {
        if seen.iter().any(|s| *s == k) {
            return Some(k);
        }
        seen.push(k);
    }
    None
}

/// Display helper for error messages on raw expressions
fn func_ty_expr(expr: &Expr) -> String {
    let n = expr.clone().with_sloc(SLoc::unknown());
    format!("{}", n)
}

/// Convenience: parse-free entry point is not provided here; use
/// [`TypeChecker::check`] on a parsed node. This free function checks a
/// source string directly.
pub fn typecheck(ctx: &Context, node: &Expr) -> Result<Rc<Expr>, Error> {
    // Re-link Var.def pointers once up front so the Let arm can infer the
    // body in place (def-based variable lookup) instead of substituting the
    // let value into the body — substitution duplicates the body per nested
    // let and makes typechecking quadratic in let depth.
    let node = crate::eval::relink(node);
    TypeChecker::new(ctx).check(&node)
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
            "forall x : Natural -> Natural"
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
        assert_eq!(ty_str("Natural/isZero"), "forall _ : Natural -> Bool");
        assert_eq!(ty_str("Natural/isZero 0"), "Bool");
        assert!(err_str("Natural/isZero True").contains("mismatch"));
        assert_eq!(ty_str("List Natural"), "Type");
        assert!(ty_str("List/map").starts_with("forall a : Type -> forall b : Type ->"));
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
            "forall Left : Natural -> <Left : Natural | Right : Bool>"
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
}
