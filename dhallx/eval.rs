//! Evaluation: shifting, substitution, alpha-equivalence, normalization.
//! Variables use name-based de Bruijn: `V(x, n)` counts intervening same-name
//! binders; parsed vars have index 0. Subst/normalize rebuild binders, so
//! `Var.def` links are only intact in parse trees.

use alloc::rc::Rc;
use alloc::vec::Vec;

#[cfg(not(feature = "std"))]
use alloc::string::ToString;

use hashbrown::HashMap;

use crate::ast::{Expr, InterpolationPart, Var, VarDef};
use crate::Context;
use crate::SLoc;

/// Builtin names this module matches on by name
const BUILTIN_FIX: &str = "fix";
pub(crate) const BUILTIN_LIST: &str = "List";
pub(crate) const BUILTIN_OPTIONAL: &str = "Optional";
/// Name alpha-normalization gives every binder
const ANON_BINDER: &str = "_";
/// Field names of the `toMap` element record
const MAP_KEY_FIELD: &str = "mapKey";
const MAP_VALUE_FIELD: &str = "mapValue";
/// Field names of a date-time literal's record form
const DATE_FIELD: &str = "date";
const TIME_FIELD: &str = "time";
const TIME_ZONE_FIELD: &str = "timeZone";
/// `Optional` alternatives, which `merge` treats as a union
const UNION_SOME: &str = "Some";
const UNION_NONE: &str = "None";

// Free variable test

/// Does `node` contain a free occurrence of `name` (`V(name, i)` with
/// `i >= same-name binders passed`)?
pub fn free_in(node: &Expr, name: &str) -> bool {
    fn go(node: &Expr, name: &str, depth: usize) -> bool {
        match &node {
            Expr::Var { var: v, .. } => v.name.as_ref() == name && v.index >= depth,
            Expr::Lambda { binder, body, .. } => {
                if let Some(t) = &binder.declared_type {
                    if go(t, name, depth) {
                        return true;
                    }
                }
                let d = depth + usize::from(binder.name.as_ref() == name);
                go(body, name, d)
            }
            Expr::Forall { binder, body, .. } => {
                if let Some(t) = &binder.declared_type {
                    if go(t, name, depth) {
                        return true;
                    }
                }
                let d = depth + usize::from(binder.name.as_ref() == name);
                go(body, name, d)
            }
            Expr::Let {
                binder,
                value,
                body,
                ..
            } => {
                if let Some(t) = &binder.declared_type {
                    if go(t, name, depth) {
                        return true;
                    }
                }
                if go(value, name, depth) {
                    return true;
                }
                let d = depth + usize::from(binder.name.as_ref() == name);
                go(body, name, d)
            }
            other => any_child(other, &mut |c| go(c, name, depth)),
        }
    }
    go(node, name, 0)
}

/// Visit each direct child of `expr` until `f` returns true; returns whether
/// the walk stopped early. This is THE enumeration of child fields: every
/// visiting tree pass goes through here, and `map_children`'s debug
/// cross-check counts its own match against this one, so a variant added to
/// `Expr` must be added here exactly once. Allocation-free: building a `Vec`
/// per node dominated the profiles.
fn try_for_each_child<'a>(expr: &'a Expr, f: &mut impl FnMut(&'a Rc<Expr>) -> bool) -> bool {
    match expr {
        Expr::Natural { .. }
        | Expr::Integer { .. }
        | Expr::Double { .. }
        | Expr::Bool { .. }
        | Expr::Text { .. }
        | Expr::Bytes { .. }
        | Expr::TimeLit { .. }
        | Expr::DateLit { .. }
        | Expr::TimeZoneLit { .. }
        | Expr::DateTimeLit { .. }
        | Expr::BytesType { .. }
        | Expr::TimeType { .. }
        | Expr::DateType { .. }
        | Expr::TimeZoneType { .. }
        | Expr::Var { .. }
        | Expr::Builtin { .. }
        | Expr::NaturalType { .. }
        | Expr::IntegerType { .. }
        | Expr::DoubleType { .. }
        | Expr::BoolType { .. }
        | Expr::TextType { .. }
        | Expr::TypeType { .. }
        | Expr::KindType { .. }
        | Expr::SortType { .. }
        | Expr::EmptyRecord { .. }
        | Expr::Import { .. } => false,
        // Map values are terms too: tree passes must see inside the leaf
        Expr::Map { map: m, .. } => m.iter_refs().into_iter().any(|(_, v)| f(v)),
        Expr::Lambda { binder, body, .. } => {
            if let Some(t) = &binder.declared_type {
                if f(t) {
                    return true;
                }
            }
            f(body)
        }
        Expr::Forall { binder, body, .. } => {
            if let Some(t) = &binder.declared_type {
                if f(t) {
                    return true;
                }
            }
            f(body)
        }
        Expr::Let {
            binder,
            value,
            body,
            ..
        } => {
            if let Some(t) = &binder.declared_type {
                if f(t) {
                    return true;
                }
            }
            f(value) || f(body)
        }
        Expr::App { func, arg, .. } => f(func) || f(arg),
        Expr::If {
            condition,
            then_branch,
            else_branch,
            ..
        } => f(condition) || f(then_branch) || f(else_branch),
        Expr::Annot {
            expr,
            type_annotation,
            ..
        }
        | Expr::Assert {
            expr,
            type_annotation,
            ..
        } => f(expr) || f(type_annotation),
        Expr::AssertEquiv { left, right, .. }
        | Expr::Combine { left, right, .. }
        | Expr::CombineTypes { left, right, .. }
        | Expr::TypeEquiv { left, right, .. }
        | Expr::Prefer { left, right, .. }
        | Expr::ListAppend {
            list: left,
            element: right,
            ..
        }
        | Expr::TypeApp {
            tycon: left,
            arg: right,
            ..
        }
        | Expr::And { left, right, .. }
        | Expr::Or { left, right, .. }
        | Expr::Equal { left, right, .. }
        | Expr::NotEqual { left, right, .. }
        | Expr::Less { left, right, .. }
        | Expr::LessOrEqual { left, right, .. }
        | Expr::Greater { left, right, .. }
        | Expr::GreaterOrEqual { left, right, .. }
        | Expr::Add { left, right, .. }
        | Expr::Subtract { left, right, .. }
        | Expr::Multiply { left, right, .. }
        | Expr::Divide { left, right, .. }
        | Expr::Modulo { left, right, .. }
        | Expr::TextConcat { left, right, .. }
        | Expr::ImportAlt { left, right, .. } => f(left) || f(right),
        Expr::Not { operand: e, .. }
        | Expr::OptionalSome { value: e, .. }
        | Expr::OptionalNone { elem_type: e, .. }
        | Expr::EmptyList { annot: e, .. } => f(e),
        Expr::Merge {
            handlers,
            union,
            annot,
            ..
        } => f(handlers) || f(union) || annot.as_ref().is_some_and(f),
        Expr::ToMap { record, annot, .. } => f(record) || annot.as_ref().is_some_and(f),
        Expr::Record { fields, .. } | Expr::RecordType { fields, .. } => {
            fields.iter().any(|(_, v)| f(v))
        }
        Expr::UnionType { alts: fields, .. } => {
            fields.iter().any(|(_, v)| v.as_ref().is_some_and(&mut *f))
        }
        Expr::FieldAccess { record, .. } | Expr::ProjectByLabels { record, .. } => f(record),
        Expr::ProjectByType {
            record, selector, ..
        } => f(record) || f(selector),
        Expr::FieldModification { record, value, .. } => f(record) || f(value),
        Expr::ListLiteral {
            elems: elements, ..
        } => elements.iter().any(f),
        Expr::ListType { elem_type: e, .. } | Expr::OptionalType { elem_type: e, .. } => f(e),
        Expr::UnionLiteral {
            value, union_type, ..
        } => f(union_type) || value.as_ref().is_some_and(f),
        Expr::InterpolatedText { parts, .. } => {
            for p in parts {
                if let InterpolationPart::Expr(e) = p {
                    if f(e) {
                        return true;
                    }
                }
            }
            false
        }
    }
}

/// Visit every direct child of `expr` (non-short-circuiting). Only used by
/// the debug cross-check in `map_children`, so gated to keep release builds
/// warning-free.
#[cfg(debug_assertions)]
fn for_each_child<'a>(expr: &'a Expr, f: &mut impl FnMut(&'a Rc<Expr>)) {
    try_for_each_child(expr, &mut |c| {
        f(c);
        false
    });
}

/// `&Expr`-yielding shorthand for the visiting passes.
fn any_child<'a>(expr: &'a Expr, f: &mut impl FnMut(&'a Expr) -> bool) -> bool {
    try_for_each_child(expr, &mut |c| f(c))
}

// Shifting

/// All names occurring free in `node` (same depth rule as `free_in`).
fn free_names(node: &Expr) -> Vec<Rc<str>> {
    fn go(node: &Expr, binders: &mut Vec<Rc<str>>, out: &mut Vec<Rc<str>>) {
        match &node {
            Expr::Var { var: v, .. } => {
                let same = binders
                    .iter()
                    .filter(|b| b.as_ref() == v.name.as_ref())
                    .count();
                if v.index >= same && !out.iter().any(|n| n.as_ref() == v.name.as_ref()) {
                    out.push(v.name.clone());
                }
            }
            Expr::Lambda { binder, body, .. } => {
                if let Some(t) = &binder.declared_type {
                    go(t, binders, out);
                }
                binders.push(binder.name.clone());
                go(body, binders, out);
                binders.pop();
            }
            Expr::Forall { binder, body, .. } => {
                if let Some(t) = &binder.declared_type {
                    go(t, binders, out);
                }
                binders.push(binder.name.clone());
                go(body, binders, out);
                binders.pop();
            }
            Expr::Let {
                binder,
                value,
                body,
                ..
            } => {
                if let Some(t) = &binder.declared_type {
                    go(t, binders, out);
                }
                go(value, binders, out);
                binders.push(binder.name.clone());
                go(body, binders, out);
                binders.pop();
            }
            other => {
                any_child(other, &mut |c| {
                    go(c, binders, out);
                    false
                });
            }
        }
    }
    let mut out = Vec::new();
    go(node, &mut Vec::new(), &mut out);
    out
}

/// Shift free occurrences of `name` in `node` by `d`.
pub fn shift(node: &Expr, d: usize, name: &str) -> Expr {
    if d == 0 || !free_in(node, name) {
        return node.clone();
    }
    fn go(node: &Expr, d: usize, name: &str, depth: usize) -> Expr {
        let sloc = node.sloc().clone();
        match &node {
            Expr::Var { var: v, .. } => {
                if v.name.as_ref() == name && v.index >= depth {
                    Expr::Var {
                        var: v.clone().shifted(d),
                        sloc,
                    }
                } else {
                    node.clone()
                }
            }
            Expr::Lambda { binder, body, .. } => {
                let b = rebuild_binder(binder, |t| Rc::new(go(t, d, name, depth)));
                let nd = depth + usize::from(binder.name.as_ref() == name);
                Expr::Lambda {
                    binder: b,
                    body: Rc::new(go(body, d, name, nd)),
                    sloc,
                }
            }
            Expr::Forall { binder, body, .. } => {
                let b = rebuild_binder(binder, |t| Rc::new(go(t, d, name, depth)));
                let nd = depth + usize::from(binder.name.as_ref() == name);
                Expr::Forall {
                    binder: b,
                    body: Rc::new(go(body, d, name, nd)),
                    sloc,
                }
            }
            Expr::Let {
                binder,
                value,
                body,
                ..
            } => {
                let v2 = Rc::new(go(value, d, name, depth));
                let b = rebuild_let_binder(binder, v2.clone(), |t| Rc::new(go(t, d, name, depth)));
                let nd = depth + usize::from(binder.name.as_ref() == name);
                Expr::Let {
                    binder: b,
                    value: v2,
                    body: Rc::new(go(body, d, name, nd)),
                    sloc,
                }
            }
            other => match map_children(other, &mut |c| Rc::new(go(c, d, name, depth))) {
                Some(e) => e.with_sloc(sloc),
                None => node.clone(),
            },
        }
    }
    go(node, d, name, 0)
}

impl Var {
    fn shifted(self, d: usize) -> Var {
        Var {
            name: self.name,
            index: self.index + d,
            def: self.def,
        }
    }
}

// Substitution

/// Remove one binder level named `name`: `V(name, 0)` stays put and
/// `V(name, i > 0)` decrements. The inverse of `shift(node, 1, name)`, used
/// when a term written under a binder is moved out of its scope.
pub fn shift_down(node: &Expr, name: &str) -> Expr {
    if !free_in(node, name) {
        return node.clone();
    }
    subst(
        node,
        name,
        &Var {
            name: Rc::from(name),
            index: 0,
            def: None,
        }
        .into_expr(),
    )
}

/// Substitute `value` for free `V(name, 0)` occurrences in `node` (beta).
/// References past the substituted binder (`V(name, i > 0)`) decrement.
pub fn subst(node: &Expr, name: &str, value: &Expr) -> Expr {
    // Names free in `value`, computed once: shifting preserves the free-name
    // set (indices only grow), so a binder named `n` needs `value` shifted
    // iff `n` is in this set — an O(1) check instead of a `free_in` walk per
    // binder.
    let free = free_names(value);
    // `depth` counts the same-name binders crossed so far, so the target is
    // `V(name, depth)` rather than `V(name, 0)`. A binder named `name` hides
    // index `depth` but not the outer occurrences that `x@n` still reaches:
    // `(\(x : T) -> \(x : T) -> x@1) a b` must substitute `a` for `x@1`.
    fn go(node: &Expr, name: &str, value: &Expr, free: &[Rc<str>], depth: usize) -> Expr {
        let sloc = node.sloc().clone();
        // shift `value` under a non-shadowing binder iff its name is free in it
        let under = |binder_name: &Rc<str>| {
            if free.iter().any(|n| n.as_ref() == binder_name.as_ref()) {
                shift(value, 1, binder_name)
            } else {
                value.clone()
            }
        };
        match &node {
            Expr::Var { var: v, .. } => {
                if v.name.as_ref() != name || v.index < depth {
                    node.clone()
                } else if v.index == depth {
                    value.clone()
                } else {
                    Var {
                        name: v.name.clone(),
                        index: v.index - 1,
                        def: v.def.clone(),
                    }
                    .into_expr()
                    .with_sloc(sloc)
                }
            }
            Expr::Lambda { binder, body, .. } => {
                // The binder's declared type is in scope of the OUTER binders,
                // so it takes `value` unshifted; only the body sits under this
                // binder and needs `value` shifted past it.
                let b = rebuild_binder(binder, |t| Rc::new(go(t, name, value, free, depth)));
                let shifted = under(&binder.name);
                let nd = depth + usize::from(binder.name.as_ref() == name);
                Expr::Lambda {
                    binder: b,
                    body: Rc::new(go(body, name, &shifted, free, nd)),
                    sloc,
                }
            }
            Expr::Forall { binder, body, .. } => {
                let b = rebuild_binder(binder, |t| Rc::new(go(t, name, value, free, depth)));
                let shifted = under(&binder.name);
                let nd = depth + usize::from(binder.name.as_ref() == name);
                Expr::Forall {
                    binder: b,
                    body: Rc::new(go(body, name, &shifted, free, nd)),
                    sloc,
                }
            }
            Expr::Let {
                binder,
                value: let_value,
                body,
                ..
            } => {
                // Same split as the binders: the let's value and annotation are
                // in scope of the outer binders, only the body is under it.
                let v2 = Rc::new(go(let_value, name, value, free, depth));
                let b = rebuild_let_binder(binder, v2.clone(), |t| {
                    Rc::new(go(t, name, value, free, depth))
                });
                let shifted = under(&binder.name);
                let nd = depth + usize::from(binder.name.as_ref() == name);
                Expr::Let {
                    binder: b,
                    value: v2,
                    body: Rc::new(go(body, name, &shifted, free, nd)),
                    sloc,
                }
            }
            other => match map_children(other, &mut |c| Rc::new(go(c, name, value, free, depth))) {
                Some(e) => e.with_sloc(sloc),
                None => node.clone(),
            },
        }
    }
    go(node, name, value, &free, 0)
}

// Let-chain inlining

/// A `let` binding ready to be inlined: its value is normalized and already
/// substituted for the bindings that precede it in the chain.
struct LetBinding {
    name: Rc<str>,
    /// `None` for a binder the body never references. Its value is not
    /// normalized (laziness), but the binder keeps its slot: removing it
    /// still shifts the de Bruijn index of every same-name reference that
    /// passes over it, so the chain's shape has to stay intact.
    value: Option<Rc<Expr>>,
    /// Names free in `value`: a binder with one of these names between an
    /// occurrence and the binding site needs `value` shifted.
    free: Vec<Rc<str>>,
}

/// Positions in a `let` chain of each binder name, outermost first.
fn chain_index(names: &[Rc<str>]) -> HashMap<Rc<str>, Vec<usize>> {
    let mut index: HashMap<Rc<str>, Vec<usize>> = HashMap::new();
    for (i, name) in names.iter().enumerate() {
        index.entry(name.clone()).or_default().push(i);
    }
    index
}

/// Which of the chain binders does `node` reference? One scope-aware pass, so
/// the laziness check costs one traversal for the whole chain instead of one
/// per binding.
fn used_bindings(
    node: &Expr,
    index: &HashMap<Rc<str>, Vec<usize>>,
    limit: usize,
    used: &mut [bool],
) {
    fn go(
        node: &Expr,
        index: &HashMap<Rc<str>, Vec<usize>>,
        limit: usize,
        pushed: &mut Vec<Rc<str>>,
        used: &mut [bool],
    ) {
        match &node {
            Expr::Var { var: v, .. } => {
                if let Some(positions) = index.get(&v.name) {
                    // only the binders before `limit` are in scope here: a
                    // value can reference the bindings before it, never a later
                    // one, so a same-name binder further down the chain must not
                    // capture the reference
                    let in_scope = positions.partition_point(|&p| p < limit);
                    let shadow = pushed.iter().filter(|n| **n == v.name).count();
                    if v.index >= shadow && v.index < shadow + in_scope {
                        used[positions[in_scope - 1 - (v.index - shadow)]] = true;
                    }
                }
            }
            Expr::Lambda { binder, body, .. } => {
                if let Some(t) = &binder.declared_type {
                    go(t, index, limit, pushed, used);
                }
                pushed.push(binder.name.clone());
                go(body, index, limit, pushed, used);
                pushed.pop();
            }
            Expr::Forall { binder, body, .. } => {
                if let Some(t) = &binder.declared_type {
                    go(t, index, limit, pushed, used);
                }
                pushed.push(binder.name.clone());
                go(body, index, limit, pushed, used);
                pushed.pop();
            }
            Expr::Let {
                binder,
                value,
                body,
                ..
            } => {
                if let Some(t) = &binder.declared_type {
                    go(t, index, limit, pushed, used);
                }
                go(value, index, limit, pushed, used);
                pushed.push(binder.name.clone());
                go(body, index, limit, pushed, used);
                pushed.pop();
            }
            other => {
                any_child(other, &mut |c| {
                    go(c, index, limit, pushed, used);
                    false
                });
            }
        }
    }
    go(node, index, limit, &mut Vec::new(), used);
}

/// Inline a whole chain of `let` bindings in one traversal.
///
/// `bindings` is the chain, outermost first, with each value already
/// normalized and already substituted for the bindings before it. This is
/// equivalent to calling `subst` once per binding from the innermost out, but
/// repeated substitution copies the body once per binding — quadratic in the
/// length of a `let` chain.
fn subst_many(node: &Rc<Expr>, bindings: &[LetBinding]) -> Rc<Expr> {
    let index = chain_index(&bindings.iter().map(|b| b.name.clone()).collect::<Vec<_>>());
    go_many(node, bindings, &index, &mut Vec::new(), false)
}

/// `force` disables sharing below a binder that was itself rebuilt: the vars
/// under it carry `def` pointers to the old binder, so they must be re-pointed
/// even when their own expression is unchanged.
fn go_many(
    node: &Rc<Expr>,
    bindings: &[LetBinding],
    index: &HashMap<Rc<str>, Vec<usize>>,
    pushed: &mut Vec<Rc<str>>,
    force: bool,
) -> Rc<Expr> {
    let sloc = node.sloc().clone();
    match &**node {
        Expr::Var { var: v, .. } => {
            let positions = index.get(&v.name);
            let count = positions.map_or(0, |p| p.len());
            // same-name binders pushed while walking the body shadow the chain
            let shadow = pushed.iter().filter(|n| **n == v.name).count();
            if v.index < shadow {
                // bound by a binder we pushed: nothing is removed between the
                // occurrence and it, so the index is unchanged
                Rc::clone(node)
            } else if v.index < shadow + count {
                let pos = positions.unwrap()[count - 1 - (v.index - shadow)];
                let b = &bindings[pos];
                // `used_bindings` marked every binder a reference reaches, so
                // a slot we get here is always filled
                let mut value = Rc::clone(
                    b.value
                        .as_ref()
                        .expect("a referenced chain binder is always kept"),
                );
                for m in &b.free {
                    // `value` was written in the chain's scope, so its free
                    // `m` counts only binders outside the chain: the chain
                    // binders are removed by this substitution, so they do not
                    // add depth. Only the binders pushed while walking the body
                    // now sit between the occurrence and that outside binder.
                    let d = pushed.iter().filter(|n| *n == m).count();
                    if d > 0 {
                        value = Rc::new(shift(&value, d, m));
                    }
                }
                value
            } else if count == 0 {
                Rc::clone(node)
            } else {
                // free, or bound above the chain: the chain binders of this
                // name are gone, so the index drops by their count
                Rc::new(
                    Var {
                        name: v.name.clone(),
                        index: v.index - count,
                        def: v.def.clone(),
                    }
                    .into_expr()
                    .with_sloc(sloc),
                )
            }
        }
        Expr::Lambda { binder, body, .. } => {
            let b = map_binder(binder, binder.value.clone(), |t| {
                go_many(t, bindings, index, pushed, force)
            });
            let changed = !Rc::ptr_eq(&b, binder);
            pushed.push(binder.name.clone());
            let nb = go_many(body, bindings, index, pushed, force || changed);
            pushed.pop();
            if !force && !changed && Rc::ptr_eq(&nb, body) {
                return Rc::clone(node);
            }
            Rc::new(Expr::Lambda {
                binder: b,
                body: nb,
                sloc,
            })
        }
        Expr::Forall { binder, body, .. } => {
            let b = map_binder(binder, binder.value.clone(), |t| {
                go_many(t, bindings, index, pushed, force)
            });
            let changed = !Rc::ptr_eq(&b, binder);
            pushed.push(binder.name.clone());
            let nb = go_many(body, bindings, index, pushed, force || changed);
            pushed.pop();
            if !force && !changed && Rc::ptr_eq(&nb, body) {
                return Rc::clone(node);
            }
            Rc::new(Expr::Forall {
                binder: b,
                body: nb,
                sloc,
            })
        }
        Expr::Let {
            binder,
            value,
            body,
            ..
        } => {
            let nv = go_many(value, bindings, index, pushed, force);
            let b = map_binder(binder, Some(Rc::clone(&nv)), |t| {
                go_many(t, bindings, index, pushed, force)
            });
            let changed = !Rc::ptr_eq(&b, binder);
            pushed.push(binder.name.clone());
            let nb = go_many(body, bindings, index, pushed, force || changed);
            pushed.pop();
            if !force && !changed && Rc::ptr_eq(&nv, value) && Rc::ptr_eq(&nb, body) {
                return Rc::clone(node);
            }
            Rc::new(Expr::Let {
                binder: b,
                value: nv,
                body: nb,
                sloc,
            })
        }
        other => {
            let mapped = map_children(other, &mut |c| go_many(c, bindings, index, pushed, force));
            match mapped {
                Some(e) => Rc::new(e.with_sloc(sloc)),
                None if force => Rc::new(other.clone().with_sloc(sloc)),
                None => Rc::clone(node),
            }
        }
    }
}

/// Re-link `Var.def` pointers to the enclosing binder (tree-rebuilding passes
/// leave them stale); re-resolved by name + de Bruijn index, like the parser.
pub fn relink(node: &Expr) -> Expr {
    match Rc::try_unwrap(relink_owned(node.clone())) {
        Ok(e) => e,
        Err(rc) => (*rc).clone(),
    }
}

/// `relink` for a tree the caller already owns: no copy of the input, and an
/// already-linked tree comes back as the same allocation.
pub(crate) fn relink_owned(node: Expr) -> Rc<Expr> {
    let root = Rc::new(node);
    let out = relink_rc(&root);
    drop(root);
    out
}

pub(crate) fn relink_rc(node: &Rc<Expr>) -> Rc<Expr> {
    /// Binders in scope, by name, outermost first: a var's def is the
    /// `index`-th same-name binder from the top, so a name->stack map makes
    /// the lookup O(1) instead of scanning the whole stack per var (which is
    /// O(depth^2) on deep binder chains).
    type BinderStack = HashMap<Rc<str>, Vec<Rc<VarDef>>>;
    fn push_binder(stack: &mut BinderStack, b: &Rc<VarDef>) {
        stack.entry(b.name.clone()).or_default().push(Rc::clone(b));
    }
    fn pop_binder(stack: &mut BinderStack, name: &Rc<str>) {
        let empty = match stack.get_mut(name) {
            Some(v) => {
                v.pop();
                v.is_empty()
            }
            None => false,
        };
        if empty {
            stack.remove(name);
        }
    }
    fn go(node: &Rc<Expr>, binders: &mut BinderStack) -> Rc<Expr> {
        let sloc = node.sloc().clone();
        match &**node {
            Expr::Var { var: v, .. } => {
                // Only re-link vars that already had a def (stale after a
                // tree-rebuilding pass). A var that was FREE must stay free:
                // imported expressions keep their free vars unbound so the
                // importer's binders never capture them.
                if v.def.is_none() {
                    return Rc::clone(node);
                }
                if let Some(b) = binders
                    .get(&v.name)
                    .and_then(|stack| stack.len().checked_sub(v.index + 1).and_then(|i| stack.get(i)))
                {
                    if v.def.as_ref().is_some_and(|d| Rc::ptr_eq(d, b)) {
                        return Rc::clone(node);
                    }
                    return Rc::new(
                        Var {
                            name: v.name.clone(),
                            index: v.index,
                            def: Some(Rc::clone(b)),
                        }
                        .into_expr()
                        .with_sloc(sloc),
                    );
                }
                Rc::clone(node)
            }
            Expr::Lambda { binder, body, .. } => {
                // the binder's annotation is in scope of the OUTER binders
                let b = map_binder(binder, binder.value.clone(), |t| go(t, binders));
                let changed = !Rc::ptr_eq(&b, binder);
                push_binder(binders, &b);
                let nb = go(body, binders);
                pop_binder(binders, &b.name);
                if !changed && Rc::ptr_eq(&nb, body) {
                    return Rc::clone(node);
                }
                Rc::new(Expr::Lambda {
                    binder: b,
                    body: nb,
                    sloc,
                })
            }
            Expr::Forall { binder, body, .. } => {
                let b = map_binder(binder, binder.value.clone(), |t| go(t, binders));
                let changed = !Rc::ptr_eq(&b, binder);
                push_binder(binders, &b);
                let nb = go(body, binders);
                pop_binder(binders, &b.name);
                if !changed && Rc::ptr_eq(&nb, body) {
                    return Rc::clone(node);
                }
                Rc::new(Expr::Forall {
                    binder: b,
                    body: nb,
                    sloc,
                })
            }
            Expr::Let {
                binder,
                value,
                body,
                ..
            } => {
                // the let binder is in scope in the body only; its annotation
                // and value see the outer binders
                let nv = go(value, binders);
                let b = map_binder(binder, Some(Rc::clone(&nv)), |t| go(t, binders));
                let changed = !Rc::ptr_eq(&b, binder);
                push_binder(binders, &b);
                let nb = go(body, binders);
                pop_binder(binders, &b.name);
                if !changed && Rc::ptr_eq(&nv, value) && Rc::ptr_eq(&nb, body) {
                    return Rc::clone(node);
                }
                Rc::new(Expr::Let {
                    binder: b,
                    value: nv,
                    body: nb,
                    sloc,
                })
            }
            other => match map_children(other, &mut |c| go(c, binders)) {
                Some(e) => Rc::new(e.with_sloc(sloc)),
                None => Rc::clone(node),
            },
        }
    }
    go(node, &mut HashMap::new())
}

// Alpha normalization / equivalence

/// Alpha-normalize: binders become `_`, vars become pure de Bruijn positions.
/// Free vars keep their names.
pub fn alpha_normalize(node: &Expr) -> Expr {
    fn go(node: &Expr, binders: &[Rc<str>]) -> Expr {
        // Locations are scrubbed so that derived structural equality of two
        // alpha-normalized terms is exactly alpha-equivalence.
        let sloc = SLoc::unknown();
        match &node {
            Expr::Var { var: v, .. } => {
                // Locate the binder positionally: scan from the innermost,
                // counting same-name binders until reaching this var's index.
                let mut same = 0;
                for (pos, b) in binders.iter().rev().enumerate() {
                    if b.as_ref() == v.name.as_ref() {
                        if same == v.index {
                            return Var {
                                name: Rc::from(ANON_BINDER),
                                index: pos,
                                def: None,
                            }
                            .into_expr()
                            .with_sloc(sloc);
                        }
                        same += 1;
                    }
                }
                // Free variable: the binders above it are gone from the
                // result, so its index drops by however many of them shared
                // its name. `same` counted exactly those.
                Var {
                    name: v.name.clone(),
                    index: v.index - same,
                    def: None,
                }
                .into_expr()
                .with_sloc(sloc)
            }
            Expr::Lambda { binder, body, .. } => {
                let b = anon_binder(binder, |t| Rc::new(go(t, binders)));
                let mut bs = binders.to_vec();
                bs.push(binder.name.clone());
                let body = go(body, &bs);
                Expr::Lambda {
                    binder: b,
                    body: Rc::new(body),
                    sloc,
                }
            }
            Expr::Forall { binder, body, .. } => {
                let b = anon_binder(binder, |t| Rc::new(go(t, binders)));
                let mut bs = binders.to_vec();
                bs.push(binder.name.clone());
                let body = go(body, &bs);
                Expr::Forall {
                    binder: b,
                    body: Rc::new(body),
                    sloc,
                }
            }
            Expr::Let {
                binder,
                value,
                body,
                ..
            } => {
                let v2 = Rc::new(go(value, binders));
                let b = anon_let_binder(binder, v2.clone(), |t| Rc::new(go(t, binders)));
                let mut bs = binders.to_vec();
                bs.push(binder.name.clone());
                let body = go(body, &bs);
                Expr::Let {
                    binder: b,
                    value: v2,
                    body: Rc::new(body),
                    sloc,
                }
            }
            // Locations are scrubbed here, so an unchanged child set still
            // needs a fresh node carrying the scrubbed location
            other => map_children(other, &mut |c| Rc::new(go(c, binders)))
                .unwrap_or_else(|| (*other).clone())
                .with_sloc(sloc),
        }
    }
    go(node, &[])
}

/// Rebuild a binder as anonymous (`_`) with an unknown location, for
/// alpha-normalization.
fn anon_binder<F: Fn(&Rc<Expr>) -> Rc<Expr>>(binder: &Rc<VarDef>, f: F) -> Rc<VarDef> {
    remap_binder(
        binder,
        Rc::from(ANON_BINDER),
        SLoc::unknown(),
        binder.value.clone(),
        f,
    )
}

/// `anon_binder` with a fresh bound value.
fn anon_let_binder<F: Fn(&Rc<Expr>) -> Rc<Expr>>(
    binder: &Rc<VarDef>,
    value: Rc<Expr>,
    f: F,
) -> Rc<VarDef> {
    remap_binder(
        binder,
        Rc::from(ANON_BINDER),
        SLoc::unknown(),
        Some(value),
        f,
    )
}

/// Are two terms alpha-equivalent? (`NaN ≡ NaN`: doubles compare by bits.)
///
/// A direct lockstep walk: it carries the binder stack so a bound var compares
/// by binder position, skips `sloc`/`def`, and stops at the first difference —
/// no tree is built. `alpha_normalize` is only for callers that need the tree.
pub fn alpha_eq(a: &Expr, b: &Expr) -> bool {
    /// Binder position of `v`, counted from the innermost binder, or — when
    /// `v` is bound outside the compared subtree — its index with the
    /// subtree's own same-named binders subtracted, so two terms that name
    /// their binders differently still compare equal. The stack holds both
    /// sides' binder names, since the two terms may name them differently.
    fn level(v: &Var, binders: &[(Rc<str>, Rc<str>)], left: bool) -> Result<usize, usize> {
        let mut same = 0;
        for (pos, (na, nb)) in binders.iter().rev().enumerate() {
            let name = if left { na } else { nb };
            if name.as_ref() == v.name.as_ref() {
                if same == v.index {
                    return Ok(pos);
                }
                same += 1;
            }
        }
        Err(v.index - same)
    }

    /// Compare two binders' declared types and values (both in scope of the
    /// outer binders), then their bodies under the binder.
    fn scoped_eq(
        ba: &Rc<VarDef>,
        bb: &Rc<VarDef>,
        va: Option<&Rc<Expr>>,
        vb: Option<&Rc<Expr>>,
        body_a: &Expr,
        body_b: &Expr,
        binders: &mut Vec<(Rc<str>, Rc<str>)>,
    ) -> bool {
        let ann = match (&ba.declared_type, &bb.declared_type) {
            (Some(x), Some(y)) => go(x, y, binders),
            (None, None) => true,
            _ => return false,
        };
        let val = match (va, vb) {
            (Some(x), Some(y)) => go(x, y, binders),
            (None, None) => true,
            _ => return false,
        };
        if !ann || !val {
            return false;
        }
        binders.push((ba.name.clone(), bb.name.clone()));
        let r = go(body_a, body_b, binders);
        binders.pop();
        r
    }

    fn go(a: &Expr, b: &Expr, binders: &mut Vec<(Rc<str>, Rc<str>)>) -> bool {
        match (a, b) {
            (Expr::Var { var: va, .. }, Expr::Var { var: vb, .. }) => {
                match (level(va, binders, true), level(vb, binders, false)) {
                    (Ok(x), Ok(y)) => x == y,
                    (Err(x), Err(y)) => {
                        // Both sides are bound outside the compared subtree.
                        // When they point at the same binder object the two
                        // terms were written in different scopes, so their
                        // indices differ but the variable is the same one.
                        if let (Some(da), Some(db)) = (&va.def, &vb.def) {
                            if Rc::ptr_eq(da, db) {
                                return true;
                            }
                        }
                        va.name == vb.name && x == y
                    }
                    _ => false,
                }
            }
            (
                Expr::Lambda {
                    binder: ba,
                    body: body_a,
                    ..
                },
                Expr::Lambda {
                    binder: bb,
                    body: body_b,
                    ..
                },
            )
            | (
                Expr::Forall {
                    binder: ba,
                    body: body_a,
                    ..
                },
                Expr::Forall {
                    binder: bb,
                    body: body_b,
                    ..
                },
            ) => scoped_eq(ba, bb, None, None, body_a, body_b, binders),
            (
                Expr::Let {
                    binder: ba,
                    value: va,
                    body: body_a,
                    ..
                },
                Expr::Let {
                    binder: bb,
                    value: vb,
                    body: body_b,
                    ..
                },
            ) => scoped_eq(ba, bb, Some(va), Some(vb), body_a, body_b, binders),

            (Expr::Natural { value: x, .. }, Expr::Natural { value: y, .. }) => x == y,
            (Expr::Integer { value: x, .. }, Expr::Integer { value: y, .. }) => x == y,
            (Expr::Bool { value: x, .. }, Expr::Bool { value: y, .. }) => x == y,
            (Expr::Text { value: x, .. }, Expr::Text { value: y, .. })
            | (Expr::Bytes { value: x, .. }, Expr::Bytes { value: y, .. })
            | (Expr::TimeLit { value: x, .. }, Expr::TimeLit { value: y, .. })
            | (Expr::DateLit { value: x, .. }, Expr::DateLit { value: y, .. })
            | (Expr::TimeZoneLit { value: x, .. }, Expr::TimeZoneLit { value: y, .. })
            | (Expr::DateTimeLit { value: x, .. }, Expr::DateTimeLit { value: y, .. }) => x == y,
            // Doubles compare by binary encoding: `NaN ≡ NaN`, `+0.0 ≢ -0.0`
            (Expr::Double { value: x, .. }, Expr::Double { value: y, .. }) => {
                x.to_bits() == y.to_bits() || (x.is_nan() && y.is_nan())
            }
            (Expr::Builtin { name: x, .. }, Expr::Builtin { name: y, .. }) => x == y,
            (Expr::Import { import: x, .. }, Expr::Import { import: y, .. }) => x == y,

            (Expr::NaturalType { .. }, Expr::NaturalType { .. })
            | (Expr::IntegerType { .. }, Expr::IntegerType { .. })
            | (Expr::DoubleType { .. }, Expr::DoubleType { .. })
            | (Expr::BoolType { .. }, Expr::BoolType { .. })
            | (Expr::TextType { .. }, Expr::TextType { .. })
            | (Expr::BytesType { .. }, Expr::BytesType { .. })
            | (Expr::TimeType { .. }, Expr::TimeType { .. })
            | (Expr::DateType { .. }, Expr::DateType { .. })
            | (Expr::TimeZoneType { .. }, Expr::TimeZoneType { .. })
            | (Expr::TypeType { .. }, Expr::TypeType { .. })
            | (Expr::KindType { .. }, Expr::KindType { .. })
            | (Expr::SortType { .. }, Expr::SortType { .. })
            | (Expr::EmptyRecord { .. }, Expr::EmptyRecord { .. }) => true,

            (
                Expr::App {
                    func: a0, arg: a1, ..
                },
                Expr::App {
                    func: b0, arg: b1, ..
                },
            )
            | (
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
            )
            | (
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
            )
            | (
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
            )
            | (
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
            )
            | (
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
            )
            | (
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
            )
            | (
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
            )
            | (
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
            )
            | (
                Expr::TypeApp {
                    tycon: a0, arg: a1, ..
                },
                Expr::TypeApp {
                    tycon: b0, arg: b1, ..
                },
            )
            | (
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
            )
            | (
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
            )
            | (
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
            )
            | (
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
            )
            | (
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
            )
            | (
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
            )
            | (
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
            )
            | (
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
            )
            | (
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
            )
            | (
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
            )
            | (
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
            )
            | (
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
            )
            | (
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
            )
            | (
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
            )
            | (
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
            )
            | (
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
            ) => go(a0, b0, binders) && go(a1, b1, binders),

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
            ) => go(a0, b0, binders) && go(a1, b1, binders) && go(a2, b2, binders),

            (Expr::Not { operand: a0, .. }, Expr::Not { operand: b0, .. })
            | (Expr::OptionalSome { value: a0, .. }, Expr::OptionalSome { value: b0, .. })
            | (
                Expr::OptionalNone { elem_type: a0, .. },
                Expr::OptionalNone { elem_type: b0, .. },
            )
            | (Expr::EmptyList { annot: a0, .. }, Expr::EmptyList { annot: b0, .. })
            | (Expr::ListType { elem_type: a0, .. }, Expr::ListType { elem_type: b0, .. })
            | (
                Expr::OptionalType { elem_type: a0, .. },
                Expr::OptionalType { elem_type: b0, .. },
            ) => go(a0, b0, binders),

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
            ) => {
                go(a0, b0, binders)
                    && go(a1, b1, binders)
                    && match (a2, b2) {
                        (Some(x), Some(y)) => go(x, y, binders),
                        (None, None) => true,
                        _ => false,
                    }
            }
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
            ) => {
                go(a0, b0, binders)
                    && match (a1, b1) {
                        (Some(x), Some(y)) => go(x, y, binders),
                        (None, None) => true,
                        _ => false,
                    }
            }

            (Expr::Record { fields: a0, .. }, Expr::Record { fields: b0, .. })
            | (Expr::RecordType { fields: a0, .. }, Expr::RecordType { fields: b0, .. }) => {
                a0.len() == b0.len()
                    && a0
                        .iter()
                        .zip(b0)
                        .all(|((ka, va), (kb, vb))| ka == kb && go(va, vb, binders))
            }
            (Expr::UnionType { alts: a0, .. }, Expr::UnionType { alts: b0, .. }) => {
                a0.len() == b0.len()
                    && a0.iter().zip(b0).all(|((ka, va), (kb, vb))| {
                        ka == kb
                            && match (va, vb) {
                                (Some(x), Some(y)) => go(x, y, binders),
                                (None, None) => true,
                                _ => false,
                            }
                    })
            }
            (
                Expr::FieldAccess {
                    record: a0,
                    field: af,
                    ..
                },
                Expr::FieldAccess {
                    record: b0,
                    field: bf,
                    ..
                },
            ) => af == bf && go(a0, b0, binders),
            (
                Expr::ProjectByLabels {
                    record: a0,
                    fields: af,
                    ..
                },
                Expr::ProjectByLabels {
                    record: b0,
                    fields: bf,
                    ..
                },
            ) => af == bf && go(a0, b0, binders),
            (
                Expr::FieldModification {
                    record: a0,
                    path: ap,
                    value: a1,
                    ..
                },
                Expr::FieldModification {
                    record: b0,
                    path: bp,
                    value: b1,
                    ..
                },
            ) => ap == bp && go(a0, b0, binders) && go(a1, b1, binders),
            (Expr::ListLiteral { elems: a0, .. }, Expr::ListLiteral { elems: b0, .. }) => {
                a0.len() == b0.len() && a0.iter().zip(b0).all(|(x, y)| go(x, y, binders))
            }
            (
                Expr::UnionLiteral {
                    constructor: ac,
                    value: av,
                    union_type: at,
                    ..
                },
                Expr::UnionLiteral {
                    constructor: bc,
                    value: bv,
                    union_type: bt,
                    ..
                },
            ) => {
                ac == bc
                    && go(at, bt, binders)
                    && match (av, bv) {
                        (Some(x), Some(y)) => go(x, y, binders),
                        (None, None) => true,
                        _ => false,
                    }
            }
            (
                Expr::InterpolatedText { parts: a0, .. },
                Expr::InterpolatedText { parts: b0, .. },
            ) => {
                a0.len() == b0.len()
                    && a0.iter().zip(b0).all(|(x, y)| match (x, y) {
                        (InterpolationPart::Text(s), InterpolationPart::Text(t)) => s == t,
                        (InterpolationPart::Expr(e), InterpolationPart::Expr(f)) => {
                            go(e, f, binders)
                        }
                        _ => false,
                    })
            }
            (Expr::Map { map: a0, .. }, Expr::Map { map: b0, .. }) => {
                a0.len() == b0.len()
                    && a0
                        .iter_refs()
                        .into_iter()
                        .zip(b0.iter_refs())
                        .all(|((ka, va), (kb, vb))| ka == kb && go(va, vb, binders))
            }

            _ => false,
        }
    }

    go(a, b, &mut Vec::new())
}

/// Judgmental equality: normalize both sides, then compare up to alpha.
pub fn judgmental_eq(ctx: &Context, a: &Rc<Expr>, b: &Rc<Expr>) -> bool {
    alpha_eq(&normalize(ctx, a), &normalize(ctx, b))
}

// Normalization

/// The builtin an application spine is headed by, if any (the head may be a
/// free var resolving to a builtin).
fn spine_head_builtin(ctx: &Context, mut cur: &Expr) -> Option<Rc<str>> {
    while let Expr::App { func, .. } = &cur {
        cur = func;
    }
    match &cur {
        Expr::Builtin { name, .. } => Some(name.clone()),
        Expr::Var { var: v, .. } if v.def.is_none() => match ctx.resolve_free_name(&v.name) {
            Some(Expr::Builtin { name, .. }) => Some(name),
            _ => None,
        },
        _ => None,
    }
}

/// Does this expression contain a `fix`-headed application? Such subterms are
/// recursive and must not be unfolded under a binder (see `normalize`).
///
/// HACK: this is a whole-subtree test, so one `fix` anywhere inside a lambda
/// body or `if` branch disables normalization of everything else in it, and
/// `normalize` then walks that subtree again. It is conservative (it never
/// unfolds a recursive term) but it loses reductions the standard performs.
// TODO: replace with a targeted "this spine must not be unfolded" check, so
// only the `fix` spine stays folded and the rest of the subtree normalizes.
fn contains_fix_app(ctx: &Context, node: &Expr) -> bool {
    if !ctx.builtins().has_fix() {
        return false;
    }
    // A `fix`-headed application is just a `fix` in the tree: the head of a
    // spine is itself a node, so walking the spine from every node (quadratic
    // in spine length) finds nothing the plain walk does not. `has_fix` is
    // true, so a free `fix` var resolves to the builtin.
    fn is_fix_head(node: &Expr) -> bool {
        matches!(node, Expr::Builtin { name, .. } if name.as_ref() == BUILTIN_FIX)
            || matches!(node, Expr::Var { var: v, .. } if v.def.is_none() && &*v.name == BUILTIN_FIX)
    }
    fn go(node: &Expr) -> bool {
        is_fix_head(node) || any_child(node, &mut go)
    }
    go(node)
}

// Number of `normalize` entries on this thread, for tests that assert a
// reduction does not re-traverse its arguments. `thread_local!` is std-only.
#[cfg(all(test, feature = "std"))]
thread_local! {
    pub(crate) static NORM_CALLS: core::cell::Cell<u64> = const { core::cell::Cell::new(0) };
}

/// One application step `f a` (`f` normalized): union ctor, type former,
/// beta, or stuck app with the normalized arg.
fn apply_arg(ctx: &Context, f: Rc<Expr>, arg: &Rc<Expr>, sloc: &SLoc) -> Rc<Expr> {
    apply_normal_arg(ctx, f, &normalize(ctx, arg), sloc)
}

/// `apply_arg` for an argument that is already normal. Callers that normalized
/// the argument themselves must use this: re-normalizing a stuck builtin
/// application costs a full traversal, and a chain of nested stuck builtins
/// would then double the work at every level (2^depth).
fn apply_normal_arg(ctx: &Context, f: Rc<Expr>, arg: &Rc<Expr>, sloc: &SLoc) -> Rc<Expr> {
    // Union constructor application: `(<...>.k) v` is the union literal
    if let Expr::FieldAccess { record, field, .. } = &*f {
        if let Expr::UnionType { alts: variants, .. } = &**record {
            if variants.iter().any(|(k, p)| k == field && p.is_some()) {
                return Rc::new(Expr::UnionLiteral {
                    constructor: field.clone(),
                    value: Some(arg.clone()),
                    union_type: record.clone(),
                    sloc: sloc.clone(),
                });
            }
        }
    }
    match &*f {
        // Type formers applied to their argument are values
        Expr::Builtin { name, .. } if name.as_ref() == BUILTIN_LIST => Rc::new(Expr::ListType {
            elem_type: arg.clone(),
            sloc: sloc.clone(),
        }),
        Expr::Builtin { name, .. } if name.as_ref() == BUILTIN_OPTIONAL => {
            Rc::new(Expr::OptionalType {
                elem_type: arg.clone(),
                sloc: sloc.clone(),
            })
        }
        Expr::Lambda { binder, body, .. } => {
            let reduced = subst(body, &binder.name, arg);
            normalize(ctx, &Rc::new(reduced))
        }
        _ => Rc::new(Expr::App {
            func: f,
            arg: arg.clone(),
            sloc: sloc.clone(),
        }),
    }
}

/// Beta-normalize a node. Reductions: fully-applied builtins, beta, let-inlining,
/// projection, `if`/`with` on literals, record combine/prefer, text concat,
/// list append, arithmetic, booleans; free vars resolve to builtins.
pub fn normalize(ctx: &Context, node: &Rc<Expr>) -> Rc<Expr> {
    #[cfg(all(test, feature = "std"))]
    NORM_CALLS.with(|c| c.set(c.get() + 1));
    let sloc = node.sloc().clone();
    match &**node {
        // Free name resolution
        Expr::Var { var: v, .. } if v.def.is_none() => match ctx.resolve_free_name(&v.name) {
            Some(resolved) => Rc::new(resolved.with_sloc(sloc)),
            None => Rc::clone(node),
        },

        // Application: walk the spine once, then either reduce a fully
        // applied builtin or apply the arguments to the normalized head
        // left to right (one spine walk per application chain, not one
        // per App node)
        Expr::App { .. } => {
            let mut raw_args: Vec<&Rc<Expr>> = Vec::new();
            let mut head = node;
            while let Expr::App { func, arg, .. } = &**head {
                raw_args.push(arg);
                head = func;
            }
            raw_args.reverse();
            let head_builtin = spine_head_builtin(ctx, head);
            if let Some(name) = &head_builtin {
                let arity = ctx.builtin_arity(name).unwrap_or(0);
                if raw_args.len() == arity {
                    // Fully applied builtin with eval semantics: reduce it
                    let args: Vec<Rc<Expr>> = raw_args.iter().map(|a| normalize(ctx, a)).collect();
                    // Err is recorded in ctx.eval_error (normalize cannot
                    // fail); the CLI surfaces it after normalization
                    if let Ok(Some(res)) = ctx.try_eval_builtin(name, &args) {
                        return normalize(ctx, &res);
                    }
                    // Refused (stuck, e.g. `List/fold` over a non-literal
                    // list): the args are already normal, so apply them
                    // without normalizing them a second time
                    let mut f = normalize(ctx, head);
                    for a in &args {
                        f = apply_normal_arg(ctx, f, a, &sloc);
                    }
                    return f;
                } else if &**name == BUILTIN_FIX && raw_args.len() > arity {
                    // `fix A f x…` delta-reduces to `f (fix A f) x…`; the inner
                    // `fix A f` stays stuck, so recursion is driven by use
                    let fix_af = Expr::app(
                        Expr::app(
                            Expr::Builtin {
                                name: Rc::from(BUILTIN_FIX),
                                sloc: sloc.clone(),
                            },
                            (**raw_args[0]).clone(),
                            sloc.clone(),
                        ),
                        (**raw_args[1]).clone(),
                        sloc.clone(),
                    );
                    let mut term = Expr::app((**raw_args[1]).clone(), fix_af, sloc.clone());
                    for extra in &raw_args[2..] {
                        term = Expr::app(term, (***extra).clone(), sloc.clone());
                    }
                    return normalize(ctx, &Rc::new(term));
                }
            }
            // Normalize the head once, apply args left to right; an
            // over-applied builtin spine still reduces its full prefix
            let mut f = normalize(ctx, head);
            let mut spine: Option<(Rc<str>, usize)> = match &head_builtin {
                Some(name) if &**name != BUILTIN_FIX => {
                    let arity = ctx.builtin_arity(name).unwrap_or(0);
                    (raw_args.len() > arity).then(|| (name.clone(), arity))
                }
                _ => None,
            };
            let mut prefix: Vec<Rc<Expr>> = Vec::new();
            for (i, a) in raw_args.iter().enumerate() {
                if let Some((name, arity)) = &spine {
                    // A builtin never discards an argument, so the prefix is
                    // normalized eagerly and reused for the reduction instead
                    // of being normalized again (see `apply_normal_arg`)
                    let a = normalize(ctx, a);
                    prefix.push(a.clone());
                    if i + 1 == *arity {
                        if let Ok(Some(res)) = ctx.try_eval_builtin(name, &prefix) {
                            f = normalize(ctx, &res);
                            spine = None;
                            prefix.clear();
                            continue;
                        }
                    }
                    f = apply_normal_arg(ctx, f, &a, &sloc);
                } else {
                    f = apply_arg(ctx, f, a, &sloc);
                }
            }
            if same_spine(&f, node) {
                return Rc::clone(node);
            }
            f
        }

        // Let inlining: normalize the value once before substituting
        // (confluence); unused values stay dropped unnormalized (lazy).
        // The whole chain of nested `let`s is inlined in one traversal:
        // substituting one binding at a time copies the body once per
        // binding, which is quadratic in the length of the chain.
        Expr::Let { .. } => {
            let mut chain: Vec<(&Rc<VarDef>, &Rc<Expr>)> = Vec::new();
            let mut cur = node;
            while let Expr::Let {
                binder,
                value,
                body,
                ..
            } = &**cur
            {
                chain.push((binder, value));
                cur = body;
            }
            let names: Vec<Rc<str>> = chain.iter().map(|(b, _)| b.name.clone()).collect();
            let index = chain_index(&names);
            let mut used = vec![false; names.len()];
            used_bindings(cur, &index, names.len(), &mut used);
            // a used binding's value can reference the bindings before it, so
            // usage propagates outwards: walk the chain innermost first
            for i in (0..chain.len()).rev() {
                if used[i] {
                    used_bindings(chain[i].1, &index, i, &mut used);
                }
            }
            let mut bindings: Vec<LetBinding> = Vec::with_capacity(chain.len());
            for (i, (binder, value)) in chain.iter().enumerate() {
                if !used[i] {
                    bindings.push(LetBinding {
                        name: binder.name.clone(),
                        value: None,
                        free: Vec::new(),
                    });
                    continue;
                }
                let value = normalize(ctx, &subst_many(value, &bindings));
                bindings.push(LetBinding {
                    name: binder.name.clone(),
                    free: free_names(&value),
                    value: Some(value),
                });
            }
            normalize(ctx, &subst_many(cur, &bindings))
        }

        // Record projection
        Expr::FieldAccess { record, field, .. } => {
            let r = normalize(ctx, record);
            // Stay stuck without reallocating when the record did not move
            let stuck = || {
                if Rc::ptr_eq(&r, record) {
                    return Rc::clone(node);
                }
                Rc::new(Expr::FieldAccess {
                    record: Rc::clone(&r),
                    field: field.clone(),
                    sloc: sloc.clone(),
                })
            };
            // Field selection distributes over record merge/prefer when one
            // operand is a record literal (standard rules)
            match &*r {
                // `t.{ ys… }.x` skips the inner projection and selects from
                // the contained record: `t.x` (standard rule, not `t.{ x }`)
                Expr::ProjectByLabels { record: inner, .. } => normalize(
                    ctx,
                    &Rc::new(Expr::FieldAccess {
                        record: inner.clone(),
                        field: field.clone(),
                        sloc,
                    }),
                ),
                Expr::Combine { left, right, .. } | Expr::Prefer { left, right, .. } => {
                    let op = |l: Rc<Expr>, rr: Rc<Expr>| -> Expr {
                        if matches!(&*r, Expr::Combine { .. }) {
                            Expr::Combine {
                                left: l,
                                right: rr,
                                sloc: SLoc::unknown(),
                            }
                        } else {
                            Expr::Prefer {
                                left: l,
                                right: rr,
                                sloc: SLoc::unknown(),
                            }
                        }
                    };
                    let l_fields = record_fields(left);
                    let r_fields = record_fields(right);
                    // left literal contains the field: keep only that field
                    // on the left — the result is already normal (the other
                    // side is abstract), so return it directly
                    if let Some(lf) = l_fields {
                        if let Some((_, v)) = lf.iter().find(|(k, _)| k.as_ref() == field.as_ref())
                        {
                            let single = Rc::new(Expr::Record {
                                fields: vec![(field.clone(), v.clone())],
                                sloc: sloc.clone(),
                            });
                            return Rc::new(Expr::FieldAccess {
                                record: Rc::new(op(single, right.clone()).with_sloc(sloc.clone())),
                                field: field.clone(),
                                sloc,
                            });
                        }
                    }
                    // right literal contains the field
                    if let Some(rf) = r_fields {
                        if let Some((_, v)) = rf.iter().find(|(k, _)| k.as_ref() == field.as_ref())
                        {
                            // prefer takes the right value directly
                            if matches!(&*r, Expr::Prefer { .. }) {
                                return v.clone();
                            }
                            // combine keeps only that field on the right
                            let single = Rc::new(Expr::Record {
                                fields: vec![(field.clone(), v.clone())],
                                sloc: sloc.clone(),
                            });
                            return Rc::new(Expr::FieldAccess {
                                record: Rc::new(op(left.clone(), single).with_sloc(sloc.clone())),
                                field: field.clone(),
                                sloc,
                            });
                        }
                    }
                    // Otherwise: if the left is a literal without the field,
                    // project into the right; else project into the left
                    let inner = if l_fields.is_some() { right } else { left };
                    normalize(
                        ctx,
                        &Rc::new(Expr::FieldAccess {
                            record: inner.clone(),
                            field: field.clone(),
                            sloc,
                        }),
                    )
                }
                Expr::Record { fields, .. } | Expr::RecordType { fields, .. } => {
                    match fields.iter().find(|(k, _)| k.as_ref() == field.as_ref()) {
                        Some((_, v)) => v.clone(),
                        None => stuck(),
                    }
                }
                // Selecting a bare alternative of a union type yields the
                // union literal directly (the constructor carries no payload)
                Expr::UnionType { alts: variants, .. }
                    if variants
                        .iter()
                        .any(|(k, p)| k.as_ref() == field.as_ref() && p.is_none()) =>
                {
                    Rc::new(Expr::UnionLiteral {
                        constructor: field.clone(),
                        value: None,
                        union_type: r,
                        sloc,
                    })
                }
                _ => stuck(),
            }
        }

        // Multi-field projection `r.{ xs… }`
        Expr::ProjectByLabels { record, fields, .. } => {
            let r = normalize(ctx, record);
            match &*r {
                // timestamps are records: projecting a date-time literal by its
                // full field set is a no-op, a subset yields the record of parts
                Expr::DateTimeLit { value: raw, .. } => {
                    // A `DateTimeLit` that did not come from the parser can be
                    // malformed; normalizing cannot fail, so stay stuck
                    let parts = match datetime_record(raw, &sloc) {
                        Some(parts) => parts,
                        None => {
                            return Rc::new(Expr::ProjectByLabels {
                                record: r,
                                fields: fields.clone(),
                                sloc,
                            })
                        }
                    };
                    let all_names: Vec<&Rc<str>> = parts.iter().map(|(k, _)| k).collect();
                    if fields.len() == parts.len() && fields.iter().all(|f| all_names.contains(&f))
                    {
                        return Rc::new(Expr::DateTimeLit {
                            value: raw.clone(),
                            sloc,
                        });
                    }
                    let kept: Vec<(Rc<str>, Rc<Expr>)> = parts
                        .into_iter()
                        .filter(|(k, _)| fields.iter().any(|f| f == k))
                        .collect();
                    if kept.is_empty() {
                        Rc::new(Expr::EmptyRecord { sloc })
                    } else {
                        Rc::new(Expr::Record { fields: kept, sloc })
                    }
                }
                // projecting a record literal keeps the selected fields
                Expr::Record {
                    fields: rec_fields, ..
                } => {
                    let kept: Vec<(Rc<str>, Rc<Expr>)> = rec_fields
                        .iter()
                        .filter(|(k, _)| fields.iter().any(|f| f == k))
                        .cloned()
                        .collect();
                    if kept.is_empty() {
                        Rc::new(Expr::EmptyRecord { sloc })
                    } else {
                        Rc::new(Expr::Record { fields: kept, sloc })
                    }
                }
                // skip an inner projection: `t.{ ys… }.{ xs… }` ⇥ `t.{ xs… }`
                Expr::ProjectByLabels { record: inner, .. } => normalize(
                    ctx,
                    &Rc::new(Expr::ProjectByLabels {
                        record: inner.clone(),
                        fields: fields.clone(),
                        sloc,
                    }),
                ),
                // distribute over a right-biased merge whose right operand is
                // a record literal: `l ⫽ { rs… }` projected by xs…
                Expr::Prefer { left, right, .. } if record_fields(right).is_some() => {
                    let rs = record_fields(right).expect("guarded by the match arm");
                    let ks: Vec<Rc<str>> = rs.iter().map(|(k, _)| k.clone()).collect();
                    let kept_r: Vec<Rc<str>> =
                        fields.iter().filter(|f| ks.contains(f)).cloned().collect();
                    let rest: Vec<Rc<str>> =
                        fields.iter().filter(|f| !ks.contains(f)).cloned().collect();
                    let proj_r = Rc::new(Expr::ProjectByLabels {
                        record: right.clone(),
                        fields: kept_r,
                        sloc: sloc.clone(),
                    });
                    let proj_l = Rc::new(Expr::ProjectByLabels {
                        record: left.clone(),
                        fields: rest,
                        sloc: sloc.clone(),
                    });
                    normalize(
                        ctx,
                        &Rc::new(Expr::Prefer {
                            left: proj_l,
                            right: proj_r,
                            sloc,
                        }),
                    )
                }
                _ => {
                    let mut sorted = fields.clone();
                    sorted.sort();
                    // `t.{}` is `{=}`; every other projection stays a
                    // projection. Reducing `t.{ x }` to `t.x` is NOT a
                    // standard rule and it loses information: `t.{ x } ⫽ r`
                    // can merge, `t.x ⫽ r` cannot.
                    if sorted.is_empty() {
                        return Rc::new(Expr::EmptyRecord { sloc });
                    }
                    if Rc::ptr_eq(&r, record) && sorted == *fields {
                        return Rc::clone(node);
                    }
                    Rc::new(Expr::ProjectByLabels {
                        record: r,
                        fields: sorted,
                        sloc,
                    })
                }
            }
        }

        // Projection by type: `r.(s)` selects the fields of the record type `s`
        Expr::ProjectByType {
            record, selector, ..
        } => {
            let r = normalize(ctx, record);
            let s = normalize(ctx, selector);
            match &*s {
                Expr::RecordType { fields, .. } => {
                    let names: Vec<Rc<str>> = fields.iter().map(|(k, _)| k.clone()).collect();
                    normalize(
                        ctx,
                        &Rc::new(Expr::ProjectByLabels {
                            record: r,
                            fields: names,
                            sloc,
                        }),
                    )
                }
                _ => {
                    if Rc::ptr_eq(&r, record) && Rc::ptr_eq(&s, selector) {
                        return Rc::clone(node);
                    }
                    Rc::new(Expr::ProjectByType {
                        record: r,
                        selector: s,
                        sloc,
                    })
                }
            }
        }

        // toMap on a record literal: key-sorted list of { mapKey, mapValue }
        Expr::ToMap { record, annot, .. } => {
            let r = normalize(ctx, record);
            let reduced = match record_fields(&r) {
                Some(fields) => {
                    let mut fields = fields.to_vec();
                    fields.sort_by(|a, b| a.0.cmp(&b.0));
                    if fields.is_empty() {
                        // Only an annotated empty record can produce a value;
                        // `EmptyList` carries the whole `List T` annotation
                        // (`typecheck.rs` expects the full type there)
                        annot.as_ref().map(|a| {
                            Rc::new(Expr::EmptyList {
                                annot: normalize(ctx, a),
                                sloc: sloc.clone(),
                            })
                        })
                    } else {
                        let elems: Vec<Rc<Expr>> = fields
                            .into_iter()
                            .map(|(k, v)| {
                                Rc::new(Expr::Record {
                                    fields: vec![
                                        (
                                            Rc::from(MAP_KEY_FIELD),
                                            Rc::new(Expr::text(k, sloc.clone())),
                                        ),
                                        (Rc::from(MAP_VALUE_FIELD), v),
                                    ],
                                    sloc: sloc.clone(),
                                })
                            })
                            .collect();
                        Some(Rc::new(Expr::ListLiteral {
                            elems,
                            sloc: sloc.clone(),
                        }))
                    }
                }
                None => None,
            };
            match reduced {
                Some(n) => n,
                None => {
                    let na = annot.as_ref().map(|a| normalize(ctx, a));
                    let annot_same = match (&na, annot) {
                        (Some(x), Some(y)) => Rc::ptr_eq(x, y),
                        (None, None) => true,
                        _ => false,
                    };
                    if Rc::ptr_eq(&r, record) && annot_same {
                        return Rc::clone(node);
                    }
                    Rc::new(Expr::ToMap {
                        record: r,
                        annot: na,
                        sloc,
                    })
                }
            }
        }

        // merge on literal handlers and union/optional value
        Expr::Merge {
            handlers,
            union,
            annot,
            ..
        } => {
            let h = normalize(ctx, handlers);
            let u = normalize(ctx, union);
            match merge_values(ctx, &h, &u) {
                Some(v) => v,
                None => {
                    let na = annot.as_ref().map(|a| normalize(ctx, a));
                    let annot_same = match (&na, annot) {
                        (Some(x), Some(y)) => Rc::ptr_eq(x, y),
                        (None, None) => true,
                        _ => false,
                    };
                    if Rc::ptr_eq(&h, handlers) && Rc::ptr_eq(&u, union) && annot_same {
                        return Rc::clone(node);
                    }
                    Rc::new(Expr::Merge {
                        handlers: h,
                        union: u,
                        annot: na,
                        sloc,
                    })
                }
            }
        }

        // Interpolated text is a normal form: normalize each part, merge
        // adjacent text chunks, drop empty text chunks; a single text chunk
        // collapses to a plain text literal
        Expr::InterpolatedText { parts, .. } => {
            let mut out: Vec<InterpolationPart> = Vec::new();
            for p in parts {
                match p {
                    InterpolationPart::Text(s) if s.is_empty() => {}
                    InterpolationPart::Text(s) => {
                        push_part(&mut out, InterpolationPart::Text(s.clone()))
                    }
                    InterpolationPart::Expr(e) => {
                        let n = normalize(ctx, e);
                        if let Expr::Text { value: s, .. } = &*n {
                            // a chunk that normalizes to a text literal merges
                            push_part(&mut out, InterpolationPart::Text(s.clone()));
                        } else if let Expr::InterpolatedText { parts: ps, .. } = &*n {
                            // a chunk that is itself interpolated splices its parts
                            for q in ps {
                                push_part(&mut out, q.clone());
                            }
                        } else {
                            push_part(&mut out, InterpolationPart::Expr(n));
                        }
                    }
                }
            }
            let unchanged = out.len() == parts.len()
                && out.iter().zip(parts).all(|(a, b)| match (a, b) {
                    (InterpolationPart::Text(x), InterpolationPart::Text(y)) => x == y,
                    (InterpolationPart::Expr(x), InterpolationPart::Expr(y)) => Rc::ptr_eq(x, y),
                    _ => false,
                });
            if unchanged {
                return Rc::clone(node);
            }
            interpolated_text(out, sloc)
        }

        // If with a literal condition
        Expr::If {
            condition,
            then_branch,
            else_branch,
            ..
        } => {
            let c = normalize(ctx, condition);
            // Lazy: only the taken branch normalizes. Stuck: both normalize,
            // unless a branch contains `fix` (must not unfold here)
            match &*c {
                Expr::Bool { value: true, .. } => return normalize(ctx, then_branch),
                Expr::Bool { value: false, .. } => return normalize(ctx, else_branch),
                _ => {}
            }
            let (t, e) = if contains_fix_app(ctx, then_branch) || contains_fix_app(ctx, else_branch)
            {
                (Rc::clone(then_branch), Rc::clone(else_branch))
            } else {
                (normalize(ctx, then_branch), normalize(ctx, else_branch))
            };
            match &*c {
                // `if x then y else y` -> y (same expression in both branches)
                _ if t == e => t,
                // `if x then True else False` -> x
                _ if matches!(&*t, Expr::Bool { value: true, .. })
                    && matches!(&*e, Expr::Bool { value: false, .. }) =>
                {
                    c
                }
                _ => {
                    if Rc::ptr_eq(&c, condition)
                        && Rc::ptr_eq(&t, then_branch)
                        && Rc::ptr_eq(&e, else_branch)
                    {
                        return Rc::clone(node);
                    }
                    Rc::new(Expr::If {
                        condition: c,
                        then_branch: t,
                        else_branch: e,
                        sloc,
                    })
                }
            }
        }

        // Annotations vanish
        Expr::Annot { expr, .. } => normalize(ctx, expr),

        // `[] : List T` keeps its (normalized) annotation (standard normal form)
        Expr::EmptyList { annot: t, .. } => stuck1(
            node,
            t,
            normalize(ctx, t),
            |annot, sloc| Expr::EmptyList { annot, sloc },
            sloc,
        ),

        // `with` on a record literal: replace/add the field, recursing into
        // nested paths; `?` descends into an `Optional`; else stuck
        Expr::FieldModification {
            record,
            path,
            value,
            ..
        } => {
            use crate::ast::PathComponent;
            let r = normalize(ctx, record);
            let v = normalize(ctx, value);
            let stuck = || {
                if Rc::ptr_eq(&r, record) && Rc::ptr_eq(&v, value) {
                    return Rc::clone(node);
                }
                Rc::new(Expr::FieldModification {
                    record: Rc::clone(&r),
                    path: path.clone(),
                    value: Rc::clone(&v),
                    sloc: sloc.clone(),
                })
            };
            match (&*r, path.first()) {
                (Expr::Record { fields, .. }, Some(PathComponent::Label(_))) => {
                    let mut fields = fields.clone();
                    with_insert(ctx, &mut fields, path, v, &sloc);
                    Rc::new(Expr::Record { fields, sloc })
                }
                (Expr::EmptyRecord { .. }, Some(PathComponent::Label(_))) => {
                    let mut fields = Vec::new();
                    with_insert(ctx, &mut fields, path, v, &sloc);
                    Rc::new(Expr::Record { fields, sloc })
                }
                (Expr::OptionalSome { value: inner, .. }, Some(PathComponent::DescendOptional)) => {
                    if path.len() == 1 {
                        Rc::new(Expr::OptionalSome { value: v, sloc })
                    } else {
                        let sub = Rc::new(Expr::FieldModification {
                            record: inner.clone(),
                            path: path[1..].to_vec(),
                            value: v,
                            sloc: sloc.clone(),
                        });
                        Rc::new(Expr::OptionalSome {
                            value: normalize(ctx, &sub),
                            sloc,
                        })
                    }
                }
                (
                    Expr::OptionalNone { elem_type: ty, .. },
                    Some(PathComponent::DescendOptional),
                ) => Rc::new(Expr::OptionalNone {
                    elem_type: ty.clone(),
                    sloc,
                }),
                _ => stuck(),
            }
        }

        // Recursive record combine on literals (`{=} ∧ x` -> x, `x ∧ {=}` -> x;
        // guarded so ill-typed combines stay stuck and fail typecheck)
        Expr::Combine { left, right, .. } => {
            let l = normalize(ctx, left);
            let r = normalize(ctx, right);
            let l_empty = matches!(&*l, Expr::EmptyRecord { .. });
            let r_empty = matches!(&*r, Expr::EmptyRecord { .. });
            if r_empty && could_be_record(&l) {
                return l;
            }
            if l_empty && could_be_record(&r) {
                return r;
            }
            // type-level combine on record types
            if matches!(&*l, Expr::RecordType { .. }) || matches!(&*r, Expr::RecordType { .. }) {
                if let Some(fields) = combine_type_fields(ctx, &l, &r, |a, b| Expr::Combine {
                    left: a,
                    right: b,
                    sloc: SLoc::unknown(),
                }) {
                    return normalize(ctx, &Rc::new(Expr::RecordType { fields, sloc }));
                }
            }
            match combine_records(&l, &r) {
                // re-normalize so merged/sorted fields recurse properly
                Some(fields) => normalize(ctx, &Rc::new(Expr::Record { fields, sloc })),
                None => stuck(
                    node,
                    left,
                    right,
                    l,
                    r,
                    |left, right, sloc| Expr::Combine { left, right, sloc },
                    sloc,
                ),
            }
        }

        // Type-level recursive combine (`⩓`) on record types
        Expr::CombineTypes { left, right, .. } => {
            let l = normalize(ctx, left);
            let r = normalize(ctx, right);
            match combine_type_fields(ctx, &l, &r, |a, b| Expr::CombineTypes {
                left: a,
                right: b,
                sloc: SLoc::unknown(),
            }) {
                Some(fields) => normalize(ctx, &Rc::new(Expr::RecordType { fields, sloc })),
                None => stuck(
                    node,
                    left,
                    right,
                    l,
                    r,
                    |left, right, sloc| Expr::CombineTypes { left, right, sloc },
                    sloc,
                ),
            }
        }

        // A bytes literal normalizes to a list of single-byte bytes literals
        Expr::Bytes { value: hex, .. } => {
            let elems: Vec<Rc<Expr>> = hex
                .as_ref()
                .as_bytes()
                .chunks(2)
                .map(|pair| {
                    Rc::new(Expr::Bytes {
                        value: Rc::from(core::str::from_utf8(pair).unwrap()),
                        sloc: sloc.clone(),
                    })
                })
                .collect();
            Rc::new(Expr::ListLiteral { elems, sloc })
        }

        // Record literals: normalize fields, sort by key, merge duplicates
        Expr::Record { fields, .. } => normalize_fields(ctx, node, fields, sloc, false),
        Expr::RecordType { fields, .. } => normalize_fields(ctx, node, fields, sloc, true),
        // Union types: sort alternatives by name
        Expr::UnionType { alts: variants, .. } => {
            let mut changed = false;
            let mut out: Vec<(Rc<str>, Option<Rc<Expr>>)> = Vec::with_capacity(variants.len());
            for (k, v) in variants {
                let nv = v.as_ref().map(|v| normalize(ctx, v));
                changed |= match (&nv, v) {
                    (Some(a), Some(b)) => !Rc::ptr_eq(a, b),
                    (None, None) => false,
                    _ => true,
                };
                out.push((k.clone(), nv));
            }
            if !changed && strictly_sorted(&out) {
                return Rc::clone(node);
            }
            out.sort_by(|a, b| a.0.cmp(&b.0));
            Rc::new(Expr::UnionType { alts: out, sloc })
        }

        // Right-biased (shallow) prefer on literals
        Expr::Prefer { left, right, .. } => {
            let l = normalize(ctx, left);
            let r = normalize(ctx, right);
            // shallow right-biased merge on record types
            if matches!(&*l, Expr::RecordType { .. }) || matches!(&*r, Expr::RecordType { .. }) {
                let lf = match &*l {
                    Expr::RecordType { fields: f, .. } => Some(f),
                    _ => None,
                };
                let rf = match &*r {
                    Expr::RecordType { fields: f, .. } => Some(f),
                    _ => None,
                };
                if let (Some(lf), Some(rf)) = (lf, rf) {
                    if let Some(fields) = merge_fields(lf, rf, &mut |_, rv| Some(Rc::clone(rv))) {
                        let mut fields = fields;
                        fields.sort_by(|a, b| a.0.cmp(&b.0));
                        return Rc::new(Expr::RecordType { fields, sloc });
                    }
                }
            }
            // `{=} ⫽ x` -> x and `x ⫽ {=}` -> x when the other side could
            // be a record (guarded so ill-typed terms stay stuck)
            let l_empty = matches!(&*l, Expr::EmptyRecord { .. });
            let r_empty = matches!(&*r, Expr::EmptyRecord { .. });
            if l_empty && could_be_record(&r) {
                return r;
            }
            if r_empty && could_be_record(&l) {
                return l;
            }
            match prefer_records(&l, &r) {
                Some(mut fields) => {
                    fields.sort_by(|a, b| a.0.cmp(&b.0));
                    Rc::new(Expr::Record { fields, sloc })
                }
                // `l₀ ≡ r` rule: judgmentally equal operands collapse to the
                // left one (`x ⫽ x` -> `x`). Both sides are already normal, so
                // alpha-equivalence is the whole test.
                None if alpha_eq(&l, &r) => l,
                None => stuck(
                    node,
                    left,
                    right,
                    l,
                    r,
                    |left, right, sloc| Expr::Prefer { left, right, sloc },
                    sloc,
                ),
            }
        }

        // Text concatenation: `l ++ r` ⇥ the interpolated text `"${l}${r}"`
        // (standard rule — `++` is never a normal form). The chain is flattened
        // first so `a ++ b ++ c` is one interpolation, and an operand that is
        // itself interpolated splices its parts instead of nesting.
        Expr::TextConcat { .. } => {
            let mut pieces: Vec<Rc<Expr>> = Vec::new();
            let mut stack: Vec<&Rc<Expr>> = vec![node];
            while let Some(n) = stack.pop() {
                match &**n {
                    Expr::TextConcat {
                        left: a, right: b, ..
                    } => {
                        stack.push(b);
                        stack.push(a);
                    }
                    _ => pieces.push(normalize(ctx, n)),
                }
            }
            let mut parts: Vec<InterpolationPart> = Vec::with_capacity(pieces.len());
            for p in pieces {
                match &*p {
                    Expr::InterpolatedText { parts: ps, .. } => {
                        for q in ps {
                            push_part(&mut parts, q.clone());
                        }
                    }
                    Expr::Text { value: s, .. } => {
                        push_part(&mut parts, InterpolationPart::Text(s.clone()))
                    }
                    _ => push_part(&mut parts, InterpolationPart::Expr(p)),
                }
            }
            interpolated_text(parts, sloc)
        }

        // List append (`[] : List T` counts as the empty list literal)
        Expr::ListAppend { list, element, .. } => {
            let l = normalize(ctx, list);
            let r = normalize(ctx, element);
            let as_elems = |n: &Expr| -> Option<Vec<Rc<Expr>>> {
                match n {
                    Expr::ListLiteral { elems: xs, .. } => Some(xs.clone()),
                    Expr::EmptyList { .. } => Some(Vec::new()),
                    _ => None,
                }
            };
            // `xs # ([] : List T)` -> xs and `([] : List T) # ys` -> ys
            if matches!(&*r, Expr::EmptyList { .. }) {
                return l;
            }
            if matches!(&*l, Expr::EmptyList { .. }) {
                return r;
            }
            match (as_elems(&l), as_elems(&r)) {
                (Some(mut xs), Some(ys)) => {
                    xs.extend(ys);
                    Rc::new(Expr::ListLiteral { elems: xs, sloc })
                }
                _ => stuck(
                    node,
                    list,
                    element,
                    l,
                    r,
                    |list, element, sloc| Expr::ListAppend {
                        list,
                        element,
                        sloc,
                    },
                    sloc,
                ),
            }
        }

        // Natural arithmetic (stays as-is unless both sides are naturals)
        Expr::Add {
            left: a, right: b, ..
        } => {
            let na = normalize(ctx, a);
            let nb = normalize(ctx, b);
            match (&*na, &*nb) {
                (Expr::Natural { value: x, .. }, Expr::Natural { value: y, .. }) => {
                    Rc::new(Expr::Natural {
                        value: x.checked_add(*y).unwrap_or(u64::MAX),
                        sloc,
                    })
                }
                // `0 + x` / `x + 0` -> x
                (Expr::Natural { value: 0, .. }, _) => nb,
                (_, Expr::Natural { value: 0, .. }) => na,
                _ => stuck(
                    node,
                    a,
                    b,
                    na,
                    nb,
                    |left, right, sloc| Expr::Add { left, right, sloc },
                    sloc,
                ),
            }
        }
        Expr::Subtract {
            left: a, right: b, ..
        } => {
            let na = normalize(ctx, a);
            let nb = normalize(ctx, b);
            match (&*na, &*nb) {
                (Expr::Natural { value: x, .. }, Expr::Natural { value: y, .. }) => {
                    Rc::new(Expr::Natural {
                        value: x.saturating_sub(*y),
                        sloc,
                    })
                }
                // `x - 0` -> x
                (_, Expr::Natural { value: 0, .. }) => na,
                _ => stuck(
                    node,
                    a,
                    b,
                    na,
                    nb,
                    |left, right, sloc| Expr::Subtract { left, right, sloc },
                    sloc,
                ),
            }
        }
        Expr::Multiply {
            left: a, right: b, ..
        } => {
            let na = normalize(ctx, a);
            let nb = normalize(ctx, b);
            match (&*na, &*nb) {
                (Expr::Natural { value: x, .. }, Expr::Natural { value: y, .. }) => {
                    Rc::new(Expr::Natural {
                        value: x.checked_mul(*y).unwrap_or(u64::MAX),
                        sloc,
                    })
                }
                // `0 * x` / `x * 0` -> 0, `1 * x` / `x * 1` -> x
                (Expr::Natural { value: 0, .. }, _) | (_, Expr::Natural { value: 0, .. }) => {
                    Rc::new(Expr::Natural { value: 0, sloc })
                }
                (Expr::Natural { value: 1, .. }, _) => nb,
                (_, Expr::Natural { value: 1, .. }) => na,
                _ => stuck(
                    node,
                    a,
                    b,
                    na,
                    nb,
                    |left, right, sloc| Expr::Multiply { left, right, sloc },
                    sloc,
                ),
            }
        }
        // Division by zero has no value: the node stays stuck rather than
        // reducing to a wrong answer
        Expr::Divide {
            left: a, right: b, ..
        } => nat_binop(
            ctx,
            node,
            a,
            b,
            sloc,
            u64::checked_div,
            |left, right, sloc| Expr::Divide { left, right, sloc },
        ),
        Expr::Modulo {
            left: a, right: b, ..
        } => nat_binop(
            ctx,
            node,
            a,
            b,
            sloc,
            u64::checked_rem,
            |left, right, sloc| Expr::Modulo { left, right, sloc },
        ),

        // Natural comparisons reduce on two literals, else stay stuck
        Expr::Less {
            left: a, right: b, ..
        } => nat_cmp(
            ctx,
            node,
            a,
            b,
            sloc,
            |x, y| x < y,
            |left, right, sloc| Expr::Less { left, right, sloc },
        ),
        Expr::LessOrEqual {
            left: a, right: b, ..
        } => nat_cmp(
            ctx,
            node,
            a,
            b,
            sloc,
            |x, y| x <= y,
            |left, right, sloc| Expr::LessOrEqual { left, right, sloc },
        ),
        Expr::Greater {
            left: a, right: b, ..
        } => nat_cmp(
            ctx,
            node,
            a,
            b,
            sloc,
            |x, y| x > y,
            |left, right, sloc| Expr::Greater { left, right, sloc },
        ),
        Expr::GreaterOrEqual {
            left: a, right: b, ..
        } => nat_cmp(
            ctx,
            node,
            a,
            b,
            sloc,
            |x, y| x >= y,
            |left, right, sloc| Expr::GreaterOrEqual { left, right, sloc },
        ),

        // Booleans; symbolic rules only fire when the other side could be a
        // Bool (else `1 && True` would reduce and hide the type error)
        Expr::And {
            left: a, right: b, ..
        } => bool_binop(
            ctx,
            node,
            a,
            b,
            sloc,
            &BoolOp {
                absorbing: false,
                op: |x, y| x && y,
            },
            |left, right, sloc| Expr::And { left, right, sloc },
        ),
        Expr::Or {
            left: a, right: b, ..
        } => bool_binop(
            ctx,
            node,
            a,
            b,
            sloc,
            &BoolOp {
                absorbing: true,
                op: |x, y| x || y,
            },
            |left, right, sloc| Expr::Or { left, right, sloc },
        ),
        Expr::Not { operand: orig, .. } => {
            let a = normalize(ctx, orig);
            match &*a {
                Expr::Bool { value: x, .. } => Rc::new(Expr::Bool { value: !x, sloc }),
                Expr::Not { operand: inner, .. } => inner.clone(),
                _ => stuck1(
                    node,
                    orig,
                    a,
                    |operand, sloc| Expr::Not { operand, sloc },
                    sloc,
                ),
            }
        }
        Expr::Equal {
            left: la,
            right: lb,
            ..
        }
        | Expr::NotEqual {
            left: la,
            right: lb,
            ..
        } => {
            let a = normalize(ctx, la);
            let b = normalize(ctx, lb);
            let negate = matches!(&**node, Expr::NotEqual { .. });
            let rebuild = |a: Rc<Expr>, b: Rc<Expr>, sloc: SLoc| {
                if negate {
                    Expr::NotEqual {
                        left: a,
                        right: b,
                        sloc,
                    }
                } else {
                    Expr::Equal {
                        left: a,
                        right: b,
                        sloc,
                    }
                }
            };
            // Equality reduces on identical literals of the basic scalar types
            let lit_eq = match (&*a, &*b) {
                (Expr::Bool { value: x, .. }, Expr::Bool { value: y, .. }) => Some(x == y),
                (Expr::Natural { value: x, .. }, Expr::Natural { value: y, .. }) => Some(x == y),
                (Expr::Integer { value: x, .. }, Expr::Integer { value: y, .. }) => Some(x == y),
                (Expr::Text { value: x, .. }, Expr::Text { value: y, .. }) => Some(x == y),
                _ => None,
            };
            if let Some(r) = lit_eq {
                return Rc::new(Expr::Bool {
                    value: if negate { !r } else { r },
                    sloc,
                });
            }
            // Symbolic rules: `x == x` -> True (`x != x` -> False), and
            // comparison against a Bool literal projects the other side
            if a == b {
                return Rc::new(Expr::Bool {
                    value: !negate,
                    sloc,
                });
            }
            // `x == True` / `x != False` project `x`; the other two negate it
            let bool_lit = |n: &Expr| match n {
                Expr::Bool { value, .. } => Some(*value),
                _ => None,
            };
            let project = |v: bool, other: Rc<Expr>, sloc: SLoc| {
                if v != negate {
                    other
                } else {
                    Rc::new(Expr::Not {
                        operand: other,
                        sloc,
                    })
                }
            };
            if let Some(v) = bool_lit(&a) {
                if could_be_bool(&b) {
                    return project(v, b, sloc);
                }
            }
            if let Some(v) = bool_lit(&b) {
                if could_be_bool(&a) {
                    return project(v, a, sloc);
                }
            }
            stuck(node, la, lb, a, b, rebuild, sloc)
        }

        // Binders: normalize annotations; a body containing `fix` stays
        // unnormalized (unfolding under the binder would diverge)
        Expr::Lambda { binder, body, .. } => {
            let b = map_binder(binder, binder.value.clone(), |t| normalize(ctx, t));
            let nb = if contains_fix_app(ctx, body) {
                Rc::clone(body)
            } else {
                normalize(ctx, body)
            };
            if Rc::ptr_eq(&b, binder) && Rc::ptr_eq(&nb, body) {
                return Rc::clone(node);
            }
            Rc::new(Expr::Lambda {
                binder: b,
                body: nb,
                sloc,
            })
        }
        Expr::Forall { binder, body, .. } => {
            let b = map_binder(binder, binder.value.clone(), |t| normalize(ctx, t));
            let nb = if contains_fix_app(ctx, body) {
                Rc::clone(body)
            } else {
                normalize(ctx, body)
            };
            if Rc::ptr_eq(&b, binder) && Rc::ptr_eq(&nb, body) {
                return Rc::clone(node);
            }
            Rc::new(Expr::Forall {
                binder: b,
                body: nb,
                sloc,
            })
        }

        // Everything else: normalize children, stay stuck. If no child moved,
        // hand back the input allocation instead of rebuilding the node.
        other => match map_children(other, &mut |c| normalize(ctx, c)) {
            Some(e) => Rc::new(e.with_sloc(sloc)),
            None => Rc::clone(node),
        },
    }
}

/// Could this normalized node still be a Bool? (Guards the symbolic boolean
/// rules so ill-typed terms like `1 && True` stay stuck and fail typecheck.)
fn could_be_bool(n: &Expr) -> bool {
    !matches!(
        &n,
        Expr::Natural { .. } | Expr::Integer { .. } | Expr::Double { .. } | Expr::Text { .. }
    )
}

/// Could this normalized node still be a record?
fn could_be_record(n: &Expr) -> bool {
    !matches!(
        &n,
        Expr::Natural { .. }
            | Expr::Integer { .. }
            | Expr::Double { .. }
            | Expr::Text { .. }
            | Expr::Bool { .. }
    )
}

/// Normalize a binary natural operator: reduces when both sides normalize
/// to natural literals, otherwise stays stuck with normalized operands.
/// `op` returns `None` for an undefined result (`x / 0`), which stays stuck.
fn nat_binop(
    ctx: &Context,
    node: &Rc<Expr>,
    a: &Rc<Expr>,
    b: &Rc<Expr>,
    sloc: SLoc,
    op: fn(u64, u64) -> Option<u64>,
    rebuild: impl Fn(Rc<Expr>, Rc<Expr>, SLoc) -> Expr,
) -> Rc<Expr> {
    let na = normalize(ctx, a);
    let nb = normalize(ctx, b);
    if let (Expr::Natural { value: x, .. }, Expr::Natural { value: y, .. }) = (&*na, &*nb) {
        if let Some(value) = op(*x, *y) {
            return Rc::new(Expr::Natural { value, sloc });
        }
    }
    stuck(node, a, b, na, nb, rebuild, sloc)
}

/// The "stay stuck" tail shared by every operator arm: rebuild the node, or
/// hand back the input allocation when neither operand moved.
///
/// Without this an already-normal tree is reallocated on every pass, and
/// because the parent's `map_children` then sees a changed child the rebuild
/// cascades to the root — so a stuck spine costs a full tree copy per pass.
fn stuck(
    node: &Rc<Expr>,
    a: &Rc<Expr>,
    b: &Rc<Expr>,
    na: Rc<Expr>,
    nb: Rc<Expr>,
    rebuild: impl Fn(Rc<Expr>, Rc<Expr>, SLoc) -> Expr,
    sloc: SLoc,
) -> Rc<Expr> {
    if Rc::ptr_eq(&na, a) && Rc::ptr_eq(&nb, b) {
        Rc::clone(node)
    } else {
        Rc::new(rebuild(na, nb, sloc))
    }
}

/// True when `a` and `b` are the same application spine, node for node.
///
/// The `App` arm rebuilds its spine one `App` at a time, so a stuck
/// application would otherwise be reallocated on every pass.
fn same_spine(a: &Rc<Expr>, b: &Rc<Expr>) -> bool {
    let mut a = a;
    let mut b = b;
    loop {
        match (&**a, &**b) {
            (
                Expr::App {
                    func: af, arg: aa, ..
                },
                Expr::App {
                    func: bf, arg: ba, ..
                },
            ) => {
                if !Rc::ptr_eq(aa, ba) {
                    return false;
                }
                a = af;
                b = bf;
            }
            _ => return Rc::ptr_eq(a, b),
        }
    }
}

/// `stuck` for the single-child arms.
fn stuck1(
    node: &Rc<Expr>,
    orig: &Rc<Expr>,
    new: Rc<Expr>,
    rebuild: impl FnOnce(Rc<Expr>, SLoc) -> Expr,
    sloc: SLoc,
) -> Rc<Expr> {
    if Rc::ptr_eq(&new, orig) {
        Rc::clone(node)
    } else {
        Rc::new(rebuild(new, sloc))
    }
}

/// Normalize a binary natural comparison: `Bool` on two literals, else stuck
/// with normalized operands.
fn nat_cmp(
    ctx: &Context,
    node: &Rc<Expr>,
    a: &Rc<Expr>,
    b: &Rc<Expr>,
    sloc: SLoc,
    op: fn(u64, u64) -> bool,
    rebuild: impl Fn(Rc<Expr>, Rc<Expr>, SLoc) -> Expr,
) -> Rc<Expr> {
    let na = normalize(ctx, a);
    let nb = normalize(ctx, b);
    if let (Expr::Natural { value: x, .. }, Expr::Natural { value: y, .. }) = (&*na, &*nb) {
        return Rc::new(Expr::Bool {
            value: op(*x, *y),
            sloc,
        });
    }
    stuck(node, a, b, na, nb, rebuild, sloc)
}

/// The constant-folding rules of a binary boolean operator: `absorbing` is
/// the value that wins against anything (`false` for `&&`, `true` for `||`);
/// its negation is the identity, which projects the other operand when that
/// could be a `Bool`. `op` folds two literal operands.
struct BoolOp {
    absorbing: bool,
    op: fn(bool, bool) -> bool,
}

/// Normalize a binary boolean operator.
fn bool_binop(
    ctx: &Context,
    node: &Rc<Expr>,
    a: &Rc<Expr>,
    b: &Rc<Expr>,
    sloc: SLoc,
    spec: &BoolOp,
    rebuild: impl Fn(Rc<Expr>, Rc<Expr>, SLoc) -> Expr,
) -> Rc<Expr> {
    let absorbing = spec.absorbing;
    let op = spec.op;
    let na = normalize(ctx, a);
    let nb = normalize(ctx, b);
    let lit = |n: &Expr| match n {
        Expr::Bool { value, .. } => Some(*value),
        _ => None,
    };
    if let (Some(x), Some(y)) = (lit(&na), lit(&nb)) {
        return Rc::new(Expr::Bool {
            value: op(x, y),
            sloc,
        });
    }
    if lit(&na) == Some(absorbing) || lit(&nb) == Some(absorbing) {
        return Rc::new(Expr::Bool {
            value: absorbing,
            sloc,
        });
    }
    let identity = !absorbing;
    if lit(&na) == Some(identity) && could_be_bool(&nb) {
        return nb;
    }
    if lit(&nb) == Some(identity) && could_be_bool(&na) {
        return na;
    }
    if na == nb {
        return na;
    }
    stuck(node, a, b, na, nb, rebuild, sloc)
}

// Record operations

/// Fields of a record literal (accepting both `Record` and `EmptyRecord`),
/// borrowed so the callers that only inspect them do not copy the list.
fn record_fields(expr: &Expr) -> Option<&[(Rc<str>, Rc<Expr>)]> {
    match expr {
        Expr::Record { fields, .. } => Some(fields),
        Expr::EmptyRecord { .. } => Some(&[]),
        _ => None,
    }
}

/// Split a date-time literal's raw text into its record form:
/// `{ date, time }` plus `timeZone` when a `±HH:MM` suffix is present.
/// Returns None when the literal is malformed.
/// Split a `YYYY-MM-DDTHH:MM:SS[.frac][±HH:MM]` literal into
/// `(date, time, timezone)`; `None` when malformed. Shared by
/// [`datetime_record`] (record value) and the typechecker (record type).
pub(crate) fn datetime_split(raw: &str) -> Option<(&str, &str, Option<&str>)> {
    let b = raw.as_bytes();
    if b.len() < 19 || b[10] != b'T' {
        return None;
    }
    let mut time_end = 19; // `YYYY-MM-DDTHH:MM:SS`
    if b.get(19) == Some(&b'.') {
        let mut n = 20;
        while matches!(b.get(n), Some(c) if c.is_ascii_digit()) {
            n += 1;
        }
        if n == 20 {
            return None;
        }
        time_end = n;
    }
    let has_tz = time_end < b.len();
    Some((
        &raw[..10],
        &raw[11..time_end],
        has_tz.then_some(&raw[time_end..]),
    ))
}

fn datetime_record(raw: &str, sloc: &SLoc) -> Option<Vec<(Rc<str>, Rc<Expr>)>> {
    let (date_s, time_s, tz_s) = datetime_split(raw)?;
    let date = Rc::from(date_s);
    let time = Rc::from(time_s);
    let mut fields: Vec<(Rc<str>, Rc<Expr>)> = vec![
        (
            Rc::from(DATE_FIELD),
            Rc::new(Expr::DateLit {
                value: date,
                sloc: sloc.clone(),
            }),
        ),
        (
            Rc::from(TIME_FIELD),
            Rc::new(Expr::TimeLit {
                value: time,
                sloc: sloc.clone(),
            }),
        ),
    ];
    if let Some(tz_s) = tz_s {
        let tz = Rc::from(tz_s);
        fields.push((
            Rc::from(TIME_ZONE_FIELD),
            Rc::new(Expr::TimeZoneLit {
                value: tz,
                sloc: sloc.clone(),
            }),
        ));
    }
    Some(fields)
}

/// Merge `right` into `left`; `overlap` combines shared keys (`None` =
/// Record literal fields, as stored in `Expr::Record`.
pub(crate) type RecordFields = Vec<(Rc<str>, Rc<Expr>)>;

/// Merges the two values of a field present on both sides of a `⫽`;
/// `None` leaves the merge stuck. Shared by record and record-type
/// combine/prefer.
pub(crate) type OverlapFn<'a> = dyn FnMut(&Rc<Expr>, &Rc<Expr>) -> Option<Rc<Expr>> + 'a;

/// Merge two field lists right-biased. Takes slices so a caller that only
/// borrows a field list does not copy it first, and hands `overlap` the
/// `Rc`s so a caller that keeps one side can share it.
pub(crate) fn merge_fields(
    left: &[(Rc<str>, Rc<Expr>)],
    right: &[(Rc<str>, Rc<Expr>)],
    overlap: &mut OverlapFn,
) -> Option<RecordFields> {
    // Normal-form field lists are sorted, so the common case is a linear
    // merge join: O(n + m) instead of a `find` per right field (O(n * m)),
    // one output allocation, every kept value an `Rc` shared with an input,
    // and the result already in normal (sorted) order.
    if strictly_sorted(left) && strictly_sorted(right) {
        let mut out = Vec::with_capacity(left.len() + right.len());
        let (mut i, mut j) = (0, 0);
        while i < left.len() && j < right.len() {
            let (lk, lv) = &left[i];
            let (rk, rv) = &right[j];
            match lk.cmp(rk) {
                core::cmp::Ordering::Less => {
                    out.push((lk.clone(), Rc::clone(lv)));
                    i += 1;
                }
                core::cmp::Ordering::Greater => {
                    out.push((rk.clone(), Rc::clone(rv)));
                    j += 1;
                }
                core::cmp::Ordering::Equal => {
                    out.push((lk.clone(), overlap(lv, rv)?));
                    i += 1;
                    j += 1;
                }
            }
        }
        out.extend(left[i..].iter().map(|(k, v)| (k.clone(), Rc::clone(v))));
        out.extend(right[j..].iter().map(|(k, v)| (k.clone(), Rc::clone(v))));
        return Some(out);
    }
    let mut out = left.to_vec();
    for (name, r_value) in right {
        if let Some(entry) = out.iter_mut().find(|(k, _)| k == name) {
            let merged = overlap(&entry.1, r_value)?;
            entry.1 = merged;
        } else {
            out.push((name.clone(), Rc::clone(r_value)));
        }
    }
    Some(out)
}

/// Are the keys strictly increasing? A normal-form field list is sorted and
/// duplicate-free, so this is the test for "already in normal form".
fn strictly_sorted<T>(fields: &[(Rc<str>, T)]) -> bool {
    fields.windows(2).all(|w| w[0].0 < w[1].0)
}

/// Normalize a record or record-type field list, sharing the input node when
/// every value came back unchanged and the keys are already in normal form.
fn normalize_fields(
    ctx: &Context,
    node: &Rc<Expr>,
    fields: &[(Rc<str>, Rc<Expr>)],
    sloc: SLoc,
    is_type: bool,
) -> Rc<Expr> {
    let mut changed = false;
    let mut out: Vec<(Rc<str>, Rc<Expr>)> = Vec::with_capacity(fields.len());
    for (k, v) in fields {
        let nv = normalize(ctx, v);
        changed |= !Rc::ptr_eq(&nv, v);
        out.push((k.clone(), nv));
    }
    if !changed && strictly_sorted(&out) {
        return Rc::clone(node);
    }
    let fields = normalize_sorted_fields(ctx, out);
    Rc::new(if is_type {
        Expr::RecordType { fields, sloc }
    } else {
        Expr::Record { fields, sloc }
    })
}

/// Normalize a record's field list: sort by key and merge duplicate keys
/// with a recursive combine (standard normal form).
fn normalize_sorted_fields(
    ctx: &Context,
    mut fields: Vec<(Rc<str>, Rc<Expr>)>,
) -> Vec<(Rc<str>, Rc<Expr>)> {
    fields.sort_by(|a, b| a.0.cmp(&b.0));
    // Sorted, so duplicates are adjacent: fold them into the previous entry.
    // A non-record duplicate keeps a stuck `a ∧ b`.
    let mut out: Vec<(Rc<str>, Rc<Expr>)> = Vec::with_capacity(fields.len());
    for (k, v) in fields {
        match out.last_mut() {
            Some((prev_k, prev_v)) if *prev_k == k => {
                let merged = match combine_records(prev_v, &v) {
                    Some(m) => Rc::new(Expr::Record {
                        fields: m,
                        sloc: v.sloc().clone(),
                    }),
                    None => normalize(
                        ctx,
                        &Rc::new(Expr::Combine {
                            left: Rc::clone(prev_v),
                            right: Rc::clone(&v),
                            sloc: v.sloc().clone(),
                        }),
                    ),
                };
                *prev_v = merged;
            }
            _ => out.push((k, v)),
        }
    }
    out
}

/// Push an interpolation part, merging it into a preceding text part
/// The normal form of a text with interpolation parts: no parts is `""`, one
/// expression part is that expression (`"${x}"` is `x`), one text part is a
/// plain literal, and anything else stays interpolated.
fn interpolated_text(mut parts: Vec<InterpolationPart>, sloc: SLoc) -> Rc<Expr> {
    match parts.len() {
        0 => Rc::new(Expr::Text {
            value: Rc::from(""),
            sloc,
        }),
        1 => match parts.pop().unwrap() {
            InterpolationPart::Expr(e) => e,
            InterpolationPart::Text(s) => Rc::new(Expr::Text { value: s, sloc }),
        },
        _ => Rc::new(Expr::InterpolatedText { parts, sloc }),
    }
}

fn push_part(out: &mut Vec<InterpolationPart>, part: InterpolationPart) {
    if matches!(&part, InterpolationPart::Text(s) if s.is_empty()) {
        return;
    }
    match (out.last_mut(), &part) {
        (Some(InterpolationPart::Text(a)), InterpolationPart::Text(b)) => {
            let mut merged = (*a).to_string();
            merged.push_str(b);
            *a = Rc::from(merged.as_str());
        }
        _ => out.push(part),
    }
}

/// Recursive combine of two record types with `op`; empty record type is the
/// identity. `None` if either side is not a record type.
fn combine_type_fields(
    ctx: &Context,
    l: &Rc<Expr>,
    r: &Rc<Expr>,
    op: fn(Rc<Expr>, Rc<Expr>) -> Expr,
) -> Option<Vec<(Rc<str>, Rc<Expr>)>> {
    let lf = match &**l {
        Expr::RecordType { fields: f, .. } => f,
        _ => return None,
    };
    let rf = match &**r {
        Expr::RecordType { fields: f, .. } => f,
        _ => return None,
    };
    if lf.is_empty() {
        return Some(rf.to_vec());
    }
    if rf.is_empty() {
        return Some(lf.to_vec());
    }
    merge_fields(lf, rf, &mut |lv, rv| {
        Some(normalize(
            ctx,
            &Rc::new(op(Rc::clone(lv), Rc::clone(rv)).with_sloc(lv.sloc().clone())),
        ))
    })
}

/// Recursive combine of two record literals: shared fields must both be
/// records; empty record is the identity.
fn combine_records(l: &Expr, r: &Expr) -> Option<Vec<(Rc<str>, Rc<Expr>)>> {
    if matches!(l, Expr::EmptyRecord { .. }) {
        return record_fields(r).map(<[_]>::to_vec);
    }
    if matches!(r, Expr::EmptyRecord { .. }) {
        return record_fields(l).map(<[_]>::to_vec);
    }
    let l_fields = record_fields(l)?;
    let r_fields = record_fields(r)?;
    merge_fields(l_fields, r_fields, &mut |lv, rv| {
        // Overlapping: both must be records, merged recursively
        combine_records(lv, rv).map(|m| {
            Rc::new(Expr::Record {
                fields: m,
                sloc: rv.sloc().clone(),
            })
        })
    })
}

/// `merge handlers union` on values: pick the handler for the union
/// alternative and either return it directly (bare alternative / `None`) or
/// apply it to the payload. `Optional` values behave as the union
/// `< None | Some : a >`. Returns `None` when the merge stays stuck.
fn merge_values(ctx: &Context, handlers: &Rc<Expr>, union: &Rc<Expr>) -> Option<Rc<Expr>> {
    let hfields = record_fields(handlers)?;
    let (name, payload): (Rc<str>, Option<&Rc<Expr>>) = match &**union {
        Expr::UnionLiteral {
            constructor, value, ..
        } => (constructor.clone(), value.as_ref()),
        Expr::OptionalSome { value: v, .. } => (Rc::from(UNION_SOME), Some(v)),
        Expr::OptionalNone { .. } => (Rc::from(UNION_NONE), None),
        _ => return None,
    };
    let (_, handler) = hfields.iter().find(|(k, _)| *k == name)?;
    match payload {
        Some(v) => match &**handler {
            Expr::Lambda { binder, body, .. } => {
                Some(normalize(ctx, &Rc::new(subst(body, &binder.name, v))))
            }
            // Non-lambda handler: apply it syntactically (may stay stuck)
            _ => Some(normalize(
                ctx,
                &Rc::new(Expr::app(
                    (**handler).clone(),
                    (**v).clone(),
                    v.sloc().clone(),
                )),
            )),
        },
        None => Some(Rc::clone(handler)),
    }
}

/// Right-biased shallow merge of two record literals (`//`)
fn prefer_records(l: &Expr, r: &Expr) -> Option<Vec<(Rc<str>, Rc<Expr>)>> {
    merge_fields(record_fields(l)?, record_fields(r)?, &mut |_, rv| {
        Some(Rc::clone(rv))
    })
}

/// Apply `record with path = value` to a record literal's field list
/// (standard `with` rules): a single-component path replaces or adds the
/// field; a longer path recurses into the existing field value, or creates
/// intermediate records when the field is absent.
fn with_insert(
    ctx: &Context,
    fields: &mut Vec<(Rc<str>, Rc<Expr>)>,
    path: &[crate::ast::PathComponent],
    value: Rc<Expr>,
    sloc: &SLoc,
) {
    use crate::ast::PathComponent;
    let (first, rest) = match path.split_first() {
        Some(pair) => pair,
        None => return,
    };
    // Callers only route `Label`-headed paths here; `?` on a record is
    // ill-typed and handled as a stuck `with` by the caller
    let label = match first {
        PathComponent::Label(l) => l.clone(),
        PathComponent::DescendOptional => return,
    };
    match fields
        .iter_mut()
        .find(|(k, _)| k.as_ref() == label.as_ref())
    {
        Some(entry) if rest.is_empty() => entry.1 = value,
        Some(entry) => {
            let inner = Rc::new(Expr::FieldModification {
                record: entry.1.clone(),
                path: rest.to_vec(),
                value,
                sloc: sloc.clone(),
            });
            entry.1 = normalize(ctx, &inner);
        }
        None => {
            let inner = if rest.is_empty() {
                value
            } else {
                let mut sub: Vec<(Rc<str>, Rc<Expr>)> = Vec::new();
                with_insert(ctx, &mut sub, rest, value, sloc);
                Rc::new(Expr::Record {
                    fields: sub,
                    sloc: sloc.clone(),
                })
            };
            fields.push((label, inner));
        }
    }
}

// Helpers

impl Var {
    fn into_expr(self) -> Expr {
        Expr::Var {
            var: self,
            sloc: SLoc::unknown(),
        }
    }
}

/// Rebuild a binder with a mapped declared type and a new bound value,
/// sharing the binder itself when both come back unchanged.
fn map_binder<F: FnMut(&Rc<Expr>) -> Rc<Expr>>(
    binder: &Rc<VarDef>,
    value: Option<Rc<Expr>>,
    f: F,
) -> Rc<VarDef> {
    let declared = binder.declared_type.as_ref().map(f);
    let same = |new: &Option<Rc<Expr>>, old: &Option<Rc<Expr>>| match (new, old) {
        (Some(a), Some(b)) => Rc::ptr_eq(a, b),
        (None, None) => true,
        _ => false,
    };
    if same(&declared, &binder.declared_type) && same(&value, &binder.value) {
        Rc::clone(binder)
    } else {
        Rc::new(VarDef {
            name: binder.name.clone(),
            sloc: binder.sloc.clone(),
            declared_type: declared,
            value,
            ty: core::cell::RefCell::new(None),
        })
    }
}

/// Rebuild a binder with a mapped declared type (and for lets, the shared
/// value), producing a fresh `VarDef`.
pub(crate) fn rebuild_binder<F: Fn(&Rc<Expr>) -> Rc<Expr>>(
    binder: &Rc<VarDef>,
    f: F,
) -> Rc<VarDef> {
    remap_binder(
        binder,
        binder.name.clone(),
        binder.sloc.clone(),
        binder.value.clone(),
        f,
    )
}

/// Rebuild a binder with a mapped declared type and a fresh bound value.
fn rebuild_let_binder<F: Fn(&Rc<Expr>) -> Rc<Expr>>(
    binder: &Rc<VarDef>,
    value: Rc<Expr>,
    f: F,
) -> Rc<VarDef> {
    remap_binder(
        binder,
        binder.name.clone(),
        binder.sloc.clone(),
        Some(value),
        f,
    )
}

/// Rebuild a binder under a new name/location with its declared type mapped
/// by `f` (let values are shared as-is), producing a fresh `VarDef`.
fn remap_binder<F: Fn(&Rc<Expr>) -> Rc<Expr>>(
    binder: &Rc<VarDef>,
    name: Rc<str>,
    sloc: SLoc,
    value: Option<Rc<Expr>>,
    f: F,
) -> Rc<VarDef> {
    Rc::new(VarDef {
        name,
        sloc,
        declared_type: binder.declared_type.as_ref().map(f),
        value,
        ty: core::cell::RefCell::new(None),
    })
}

/// Map every direct child of an expression with `f`.
///
/// Returns `None` when every mapped child came back as the same allocation, so
/// the caller can hand back the node it already has instead of rebuilding it.
/// That is what makes normalizing an already-normal tree allocation-free.
///
// TODO: the sharing invariant does not hold yet for `App`, the binary
// operators, field access, `Merge` and `ToMap`: those arms rebuild
// unconditionally, so `Some` comes back even when nothing changed.
pub(crate) fn map_children<F: FnMut(&Rc<Expr>) -> Rc<Expr>>(
    expr: &Expr,
    f: &mut F,
) -> Option<Expr> {
    let mut changed = false;
    let mut mapped = 0usize;
    let out = {
        let mut n = |c: &Rc<Expr>| {
            mapped += 1;
            let out = f(c);
            changed |= !Rc::ptr_eq(&out, c);
            out
        };
        // Build the rebuilt node only when a child actually moved: an
        // already-normal tree must cost no allocations at all.
        macro_rules! rebuilt {
            ($e:expr) => {
                if changed {
                    Some($e)
                } else {
                    None
                }
            };
        }
        match expr {
            Expr::Natural { .. }
            | Expr::Integer { .. }
            | Expr::Double { .. }
            | Expr::Bool { .. }
            | Expr::Text { .. }
            | Expr::Bytes { .. }
            | Expr::TimeLit { .. }
            | Expr::DateLit { .. }
            | Expr::TimeZoneLit { .. }
            | Expr::DateTimeLit { .. }
            | Expr::BytesType { .. }
            | Expr::TimeType { .. }
            | Expr::DateType { .. }
            | Expr::TimeZoneType { .. }
            | Expr::Var { .. }
            | Expr::Builtin { .. }
            | Expr::NaturalType { .. }
            | Expr::IntegerType { .. }
            | Expr::DoubleType { .. }
            | Expr::BoolType { .. }
            | Expr::TextType { .. }
            | Expr::TypeType { .. }
            | Expr::KindType { .. }
            | Expr::SortType { .. }
            | Expr::EmptyRecord { .. }
            | Expr::Import { .. } => None,
            // Map values are terms too: map them first, and only rebuild the
            // tree (n node allocations) when one of them actually moved
            Expr::Map { map: m, .. } => {
                let mut map_changed = false;
                let mapped_entries: Vec<(crate::map::MapKey, Rc<Expr>)> = m
                    .iter_refs()
                    .into_iter()
                    .map(|(k, v)| {
                        let nv = n(v);
                        map_changed |= !Rc::ptr_eq(&nv, v);
                        (k, nv)
                    })
                    .collect();
                if !map_changed {
                    None
                } else {
                    let mut out = crate::map::PMap::new();
                    for (k, v) in mapped_entries {
                        out = out.insert(k, v);
                    }
                    Some(Expr::Map {
                        map: Rc::new(out),
                        sloc: SLoc::unknown(),
                    })
                }
            }
            Expr::App { func, arg, .. } => {
                let (nf, na) = (n(func), n(arg));
                rebuilt!(Expr::App {
                    func: nf,
                    arg: na,
                    sloc: SLoc::unknown(),
                })
            }
            Expr::If {
                condition,
                then_branch,
                else_branch,
                ..
            } => {
                let (nc, nt, ne) = (n(condition), n(then_branch), n(else_branch));
                rebuilt!(Expr::If {
                    condition: nc,
                    then_branch: nt,
                    else_branch: ne,
                    sloc: SLoc::unknown(),
                })
            }
            Expr::Annot {
                expr,
                type_annotation,
                ..
            } => {
                let (ne, nt) = (n(expr), n(type_annotation));
                rebuilt!(Expr::Annot {
                    expr: ne,
                    type_annotation: nt,
                    sloc: SLoc::unknown(),
                })
            }
            Expr::Assert {
                expr,
                type_annotation,
                ..
            } => {
                let (ne, nt) = (n(expr), n(type_annotation));
                rebuilt!(Expr::Assert {
                    expr: ne,
                    type_annotation: nt,
                    sloc: SLoc::unknown(),
                })
            }
            Expr::Merge {
                handlers,
                union,
                annot,
                ..
            } => {
                let (nh, nu) = (n(handlers), n(union));
                let na = annot.as_ref().map(&mut n);
                rebuilt!(Expr::Merge {
                    handlers: nh,
                    union: nu,
                    annot: na,
                    sloc: SLoc::unknown(),
                })
            }
            Expr::ToMap { record, annot, .. } => {
                let nr = n(record);
                let na = annot.as_ref().map(&mut n);
                rebuilt!(Expr::ToMap {
                    record: nr,
                    annot: na,
                    sloc: SLoc::unknown(),
                })
            }
            Expr::Record { fields, .. } => {
                let nf: Vec<(Rc<str>, Rc<Expr>)> =
                    fields.iter().map(|(k, v)| (k.clone(), n(v))).collect();
                rebuilt!(Expr::Record {
                    fields: nf,
                    sloc: SLoc::unknown(),
                })
            }
            Expr::RecordType { fields, .. } => {
                let nf: Vec<(Rc<str>, Rc<Expr>)> =
                    fields.iter().map(|(k, v)| (k.clone(), n(v))).collect();
                rebuilt!(Expr::RecordType {
                    fields: nf,
                    sloc: SLoc::unknown(),
                })
            }
            Expr::FieldAccess { record, field, .. } => {
                let nr = n(record);
                rebuilt!(Expr::FieldAccess {
                    record: nr,
                    field: field.clone(),
                    sloc: SLoc::unknown(),
                })
            }
            Expr::ProjectByLabels { record, fields, .. } => {
                let nr = n(record);
                rebuilt!(Expr::ProjectByLabels {
                    record: nr,
                    fields: fields.clone(),
                    sloc: SLoc::unknown(),
                })
            }
            Expr::ProjectByType {
                record, selector, ..
            } => {
                let (nr, ns) = (n(record), n(selector));
                rebuilt!(Expr::ProjectByType {
                    record: nr,
                    selector: ns,
                    sloc: SLoc::unknown(),
                })
            }
            Expr::FieldModification {
                record,
                path,
                value,
                ..
            } => {
                let (nr, nv) = (n(record), n(value));
                rebuilt!(Expr::FieldModification {
                    record: nr,
                    path: path.clone(),
                    value: nv,
                    sloc: SLoc::unknown(),
                })
            }
            Expr::ListLiteral {
                elems: elements, ..
            } => {
                let ne: Vec<Rc<Expr>> = elements.iter().map(&mut n).collect();
                rebuilt!(Expr::ListLiteral {
                    elems: ne,
                    sloc: SLoc::unknown(),
                })
            }
            Expr::EmptyList { annot: t, .. } => {
                let nt = n(t);
                rebuilt!(Expr::EmptyList {
                    annot: nt,
                    sloc: SLoc::unknown(),
                })
            }
            Expr::ListType { elem_type: t, .. } => {
                let nt = n(t);
                rebuilt!(Expr::ListType {
                    elem_type: nt,
                    sloc: SLoc::unknown(),
                })
            }
            Expr::ListAppend { list, element, .. } => {
                let (nl, ne) = (n(list), n(element));
                rebuilt!(Expr::ListAppend {
                    list: nl,
                    element: ne,
                    sloc: SLoc::unknown(),
                })
            }
            Expr::OptionalSome { value: v, .. } => {
                let nv = n(v);
                rebuilt!(Expr::OptionalSome {
                    value: nv,
                    sloc: SLoc::unknown(),
                })
            }
            Expr::OptionalNone { elem_type: t, .. } => {
                let nt = n(t);
                rebuilt!(Expr::OptionalNone {
                    elem_type: nt,
                    sloc: SLoc::unknown(),
                })
            }
            Expr::OptionalType { elem_type: t, .. } => {
                let nt = n(t);
                rebuilt!(Expr::OptionalType {
                    elem_type: nt,
                    sloc: SLoc::unknown(),
                })
            }
            Expr::UnionLiteral {
                constructor,
                value,
                union_type,
                ..
            } => {
                let nu = n(union_type);
                let nv = value.as_ref().map(&mut n);
                rebuilt!(Expr::UnionLiteral {
                    constructor: constructor.clone(),
                    value: nv,
                    union_type: nu,
                    sloc: SLoc::unknown(),
                })
            }
            Expr::UnionType { alts: variants, .. } => {
                let na: Vec<(Rc<str>, Option<Rc<Expr>>)> = variants
                    .iter()
                    .map(|(k, v)| (k.clone(), v.as_ref().map(&mut n)))
                    .collect();
                rebuilt!(Expr::UnionType {
                    alts: na,
                    sloc: SLoc::unknown(),
                })
            }
            Expr::TypeApp { tycon, arg, .. } => {
                let (nt, na) = (n(tycon), n(arg));
                rebuilt!(Expr::TypeApp {
                    tycon: nt,
                    arg: na,
                    sloc: SLoc::unknown(),
                })
            }
            Expr::InterpolatedText { parts, .. } => {
                let np: Vec<InterpolationPart> = parts
                    .iter()
                    .map(|p| match p {
                        InterpolationPart::Text(t) => InterpolationPart::Text(t.clone()),
                        InterpolationPart::Expr(e) => InterpolationPart::Expr(n(e)),
                    })
                    .collect();
                rebuilt!(Expr::InterpolatedText {
                    parts: np,
                    sloc: SLoc::unknown(),
                })
            }
            // Every remaining variant is a binary operator: `left`/`right`
            // plus the variant tag, which `expr` still carries.
            Expr::AssertEquiv { left, right, .. }
            | Expr::Combine { left, right, .. }
            | Expr::CombineTypes { left, right, .. }
            | Expr::TypeEquiv { left, right, .. }
            | Expr::Prefer { left, right, .. }
            | Expr::ImportAlt { left, right, .. }
            | Expr::And { left, right, .. }
            | Expr::Or { left, right, .. }
            | Expr::Equal { left, right, .. }
            | Expr::NotEqual { left, right, .. }
            | Expr::Less { left, right, .. }
            | Expr::LessOrEqual { left, right, .. }
            | Expr::Greater { left, right, .. }
            | Expr::GreaterOrEqual { left, right, .. }
            | Expr::Add { left, right, .. }
            | Expr::Subtract { left, right, .. }
            | Expr::Multiply { left, right, .. }
            | Expr::Divide { left, right, .. }
            | Expr::Modulo { left, right, .. }
            | Expr::TextConcat { left, right, .. } => {
                let (nl, nr) = (n(left), n(right));
                rebuilt!(match expr {
                    Expr::AssertEquiv { .. } => Expr::AssertEquiv {
                        left: nl,
                        right: nr,
                        sloc: SLoc::unknown(),
                    },
                    Expr::Combine { .. } => Expr::Combine {
                        left: nl,
                        right: nr,
                        sloc: SLoc::unknown(),
                    },
                    Expr::CombineTypes { .. } => Expr::CombineTypes {
                        left: nl,
                        right: nr,
                        sloc: SLoc::unknown(),
                    },
                    Expr::TypeEquiv { .. } => Expr::TypeEquiv {
                        left: nl,
                        right: nr,
                        sloc: SLoc::unknown(),
                    },
                    Expr::Prefer { .. } => Expr::Prefer {
                        left: nl,
                        right: nr,
                        sloc: SLoc::unknown(),
                    },
                    Expr::ImportAlt { .. } => Expr::ImportAlt {
                        left: nl,
                        right: nr,
                        sloc: SLoc::unknown(),
                    },
                    Expr::And { .. } => Expr::And {
                        left: nl,
                        right: nr,
                        sloc: SLoc::unknown(),
                    },
                    Expr::Or { .. } => Expr::Or {
                        left: nl,
                        right: nr,
                        sloc: SLoc::unknown(),
                    },
                    Expr::Equal { .. } => Expr::Equal {
                        left: nl,
                        right: nr,
                        sloc: SLoc::unknown(),
                    },
                    Expr::NotEqual { .. } => Expr::NotEqual {
                        left: nl,
                        right: nr,
                        sloc: SLoc::unknown(),
                    },
                    Expr::Less { .. } => Expr::Less {
                        left: nl,
                        right: nr,
                        sloc: SLoc::unknown(),
                    },
                    Expr::LessOrEqual { .. } => Expr::LessOrEqual {
                        left: nl,
                        right: nr,
                        sloc: SLoc::unknown(),
                    },
                    Expr::Greater { .. } => Expr::Greater {
                        left: nl,
                        right: nr,
                        sloc: SLoc::unknown(),
                    },
                    Expr::GreaterOrEqual { .. } => Expr::GreaterOrEqual {
                        left: nl,
                        right: nr,
                        sloc: SLoc::unknown(),
                    },
                    Expr::Add { .. } => Expr::Add {
                        left: nl,
                        right: nr,
                        sloc: SLoc::unknown(),
                    },
                    Expr::Subtract { .. } => Expr::Subtract {
                        left: nl,
                        right: nr,
                        sloc: SLoc::unknown(),
                    },
                    Expr::Multiply { .. } => Expr::Multiply {
                        left: nl,
                        right: nr,
                        sloc: SLoc::unknown(),
                    },
                    Expr::Divide { .. } => Expr::Divide {
                        left: nl,
                        right: nr,
                        sloc: SLoc::unknown(),
                    },
                    Expr::Modulo { .. } => Expr::Modulo {
                        left: nl,
                        right: nr,
                        sloc: SLoc::unknown(),
                    },
                    Expr::TextConcat { .. } => Expr::TextConcat {
                        left: nl,
                        right: nr,
                        sloc: SLoc::unknown(),
                    },
                    _ => unreachable!("binary-operator arm matched a non-binary variant"),
                })
            }
            Expr::Not { operand: a, .. } => {
                let na = n(a);
                rebuilt!(Expr::Not {
                    operand: na,
                    sloc: SLoc::unknown(),
                })
            }
            // Binders are handled by callers that rebuild binders
            Expr::Lambda { .. } | Expr::Forall { .. } | Expr::Let { .. } => {
                unreachable!("binder expressions must be rebuilt by their callers")
            }
        }
    };
    // This match and `try_for_each_child` are two parallel enumerations of the
    // same children. A disagreement drops a subtree from every tree pass that
    // goes through here, which corrupts terms instead of failing loudly, so
    // check that they visit the same number of children.
    #[cfg(debug_assertions)]
    {
        let mut visited = 0usize;
        for_each_child(expr, &mut |_| visited += 1);
        debug_assert_eq!(
            mapped, visited,
            "map_children mapped {} children but try_for_each_child visits {}",
            mapped, visited
        );
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ast::Parser;
    use alloc::string::String;

    fn parse(s: &str) -> Rc<Expr> {
        Rc::new(Parser::parse_source(s).expect("parse failed"))
    }

    fn norm_str(s: &str) -> String {
        let ctx = Context::new();
        format!("{}", normalize(&ctx, &parse(s)))
    }

    #[test]
    fn beta_reduction() {
        assert_eq!(norm_str("(\\(x : Natural) -> x) 42"), "42");
        assert_eq!(norm_str("(\\(x : Natural) -> x + 1) 41"), "42");
    }

    #[test]
    fn any_payload() {
        let mut ctx = Context::new();
        crate::register_superset_builtins(&mut ctx);
        let norm = |s: &str| {
            let node = Parser::parse_source_with_ctx(s, &ctx).expect("parse failed");
            format!("{}", normalize(&ctx, &Rc::new(node)))
        };
        // `Any/from` stays an opaque application spine; args still normalize
        assert_eq!(norm("Any/from Natural (1 + 1)"), "Any/from Natural 2");
        // `Any/to` unpacks on a subtype payload, `None` on a mismatch, and
        // stays stuck on a non-payload argument
        assert_eq!(norm("Any/to Natural (Any/from Natural 1)"), "Some 1");
        assert_eq!(norm("Any/to Natural (Any/from Text \"x\")"), "None Natural");
        assert_eq!(
            norm("Any/to { a : Natural, b : Text } (Any/from { a : Natural } { a = 1 })"),
            "Some { a = 1 }"
        );
        assert_eq!(norm("Any/to Natural 1"), "Any/to Natural 1");
    }

    #[test]
    fn let_inlining() {
        assert_eq!(norm_str("let x = 42 in x"), "42");
        assert_eq!(norm_str("let x = 1 in let y = 2 in x + y"), "3");
    }

    #[test]
    fn nested_repeated_lets() {
        // Each let doubles the previous binder's occurrences; the let-value
        // is normalized once before substitution, so this stays linear
        // (x_n = 2^n) instead of re-normalizing per occurrence.
        let mut src = String::from("let x0 = 1 in ");
        for i in 1..=20 {
            src.push_str(&format!("let x{i} = x{} + x{} in ", i - 1, i - 1));
        }
        src.push_str("x20");
        assert_eq!(norm_str(&src), "1048576");
        // An unused let value is dropped unnormalized (lazy), as before —
        // even a divergent one (fix) must not be evaluated when unused
        assert_eq!(norm_str("let unused = 1 + 1 in 42"), "42");
        let mut ctx = Context::new();
        crate::register_superset_builtins(&mut ctx);
        let node = Parser::parse_source_with_ctx(
            "let unused = fix Natural (\\r : Natural -> r) 0 in 42",
            &ctx,
        )
        .unwrap();
        assert_eq!(format!("{}", normalize(&ctx, &Rc::new(node))), "42");
    }

    #[test]
    fn list_fold_is_a_right_fold() {
        // `List/fold a [ x1, x2, x3 ] list f z` is `f x1 (f x2 (f x3 z))`.
        // Folding forwards reverses every non-commutative accumulator.
        assert_eq!(
            norm_str(
                "List/fold Natural [ 1, 2, 3 ] Text \
                 (\\(x : Natural) -> \\(r : Text) -> r ++ Natural/show x) \"\""
            ),
            "\"321\""
        );
        // `List/build` is defined through the fold, so it must keep order too
        assert_eq!(
            norm_str(
                "List/build Natural (\\(list : Type) -> \\(cons : Natural -> list -> list) -> \
                 \\(nil : list) -> cons 1 (cons 2 nil))"
            ),
            "[1, 2]"
        );
    }

    #[cfg(feature = "std")]
    #[test]
    fn refused_builtin_args_normalized_once() {
        // `List/fold` over a non-literal list refuses, so the application stays
        // stuck. Its arguments must not be normalized a second time on the way
        // out: a chain of nested stuck folds would then double the work at
        // every level (2^depth). `append` below is `List/build` + `List/fold`,
        // so folding with it builds exactly such a chain.
        let mut src = String::from(
            "let append = \\(a : Type) -> \\(xs : List a) -> \\(ys : List a) ->\n\
             List/build a (\\(list : Type) -> \\(cons : a -> list -> list) -> \\(nil : list) ->\n\
             List/fold a xs list (\\(x : a) -> \\(rest : list) -> cons x rest)\n\
             (List/fold a ys list (\\(y : a) -> \\(rest2 : list) -> cons y rest2) nil))\n\
             in \\(b : Bool) ->\n\
             List/fold Text [ ",
        );
        for i in 0..16 {
            if i > 0 {
                src.push_str(", ");
            }
            src.push_str(&format!("\"s{i}.cc\""));
        }
        src.push_str(
            " ] (List Text)\n\
             (\\(x : Text) -> \\(r : List Text) -> append Text r (if b then [ x ] else ([] : List Text)))\n\
             ([] : List Text)",
        );
        let ctx = Context::new();
        let node = parse(&src);
        NORM_CALLS.with(|c| c.set(0));
        let out = normalize(&ctx, &node);
        let calls = NORM_CALLS.with(|c| c.get());
        // Linear in the 16 elements (~6.7k); the doubling bug ran 2^16+ times
        assert!(calls < 20_000, "normalize entered {calls} times");
        assert!(format!("{}", out).contains("s15.cc"));
    }

    #[test]
    fn shadowing_in_substitution() {
        // A free `x` substituted under a `y` binder survives as a free `x`
        let n = norm_str("(\\(x : Natural) -> \\(y : Natural) -> x) x");
        assert!(n.contains("x"));
    }

    #[test]
    fn projection() {
        assert_eq!(norm_str("{ a = 1, b = 2 }.a"), "1");
        assert_eq!(norm_str("let r = { a = \"hi\" } in r.a"), "\"hi\"");
    }

    #[test]
    fn if_normalization() {
        assert_eq!(norm_str("if True then 1 else 2"), "1");
        assert_eq!(norm_str("if False then 1 else 2"), "2");
        assert_eq!(norm_str("if 1 == 1 then 3 else 4"), "3");
    }

    #[test]
    fn with_expression() {
        assert_eq!(norm_str("{ a = 1 } with a = 2"), "{ a = 2 }");
    }

    #[test]
    fn combine_and_prefer() {
        assert_eq!(norm_str("{ a = 1 } ∧ { b = 2 }"), "{ a = 1, b = 2 }");
        // Recursive combine
        assert_eq!(
            norm_str("{ a = { x = 1 } } ∧ { a = { y = 2 } }"),
            "{ a = { x = 1, y = 2 } }"
        );
        // Prefer: right wins, shallow
        assert_eq!(
            norm_str("{ a = 1, b = 2 } // { b = 3, c = 4 }"),
            "{ a = 1, b = 3, c = 4 }"
        );
    }

    #[test]
    fn operators() {
        assert_eq!(norm_str("1 + 2 * 3"), "7");
        assert_eq!(norm_str("\"foo\" ++ \"bar\""), "\"foobar\"");
        assert_eq!(norm_str("[1, 2] # [3]"), "[1, 2, 3]");
        assert_eq!(norm_str("True && False"), "False");
        assert_eq!(norm_str("!False"), "True");
        assert_eq!(norm_str("5 - 3"), "2");
        assert_eq!(norm_str("3 - 5"), "0"); // saturating
                                            // boolean identities
        assert_eq!(norm_str("\\x : Bool -> True && x"), "\\x : Bool -> x");
        assert_eq!(norm_str("\\x : Bool -> False || x"), "\\x : Bool -> x");
        assert_eq!(norm_str("\\x : Bool -> x && x"), "\\x : Bool -> x");
        // empty text concat identity
        assert_eq!(norm_str("\\x : Text -> \"\" ++ x"), "\\x : Text -> x");
    }

    #[test]
    fn unions_and_merge() {
        // `.Ctor` is field access on the union type; applying it builds the literal
        assert_eq!(
            norm_str("<A : Natural | B : Bool>.A 1"),
            "<A : Natural | B : Bool>.A 1"
        );
        // bare alternative constructor is a value of the union type
        assert_eq!(norm_str("<a | b : Natural>.a"), "<a | b : Natural>.a");
        // merge reduces on literals
        assert_eq!(
            norm_str("merge { a = 1, b = \\n : Natural -> n } (<a | b : Natural>.b 2)"),
            "2"
        );
        assert_eq!(norm_str("merge { a = True } <a>.a"), "True");
        assert_eq!(
            norm_str("merge { None = False, Some = \\b : Bool -> b } (Some True)"),
            "True"
        );
        // merge with a non-lambda handler applies it syntactically
        assert_eq!(
            norm_str(
                "\\f : Natural -> Natural -> \\x : Natural -> merge { a = f } (<a : Natural>.a x)"
            ),
            "\\f : Natural -> Natural -> \\x : Natural -> f x"
        );
    }

    #[test]
    fn interpolation_and_higher_order_builtins() {
        assert_eq!(
            norm_str("let x = \"world\" in \"hello ${x}!\""),
            "\"hello world!\""
        );
        // `"${x}"` is just `x` (single-chunk interpolation collapses)
        assert_eq!(norm_str("\\x : Text -> \"${x}\""), "\\x : Text -> x");
        // nested interpolation splices and collapses the same way
        assert_eq!(norm_str("\\x : Text -> \"${\"${x}\"}\""), "\\x : Text -> x");
        // Natural/fold and Natural/build
        assert_eq!(
            norm_str("Natural/fold 3 Natural (\\x : Natural -> x + 1) 0"),
            "3"
        );
        assert_eq!(
            norm_str("Natural/build (λ(n : Type) → λ(s : n → n) → λ(z : n) → s (s z))"),
            "2"
        );
        // List/build
        assert_eq!(
            norm_str("List/build Natural (λ(l : Type) → λ(c : Natural → l → l) → λ(n : l) → c 1 (c 2 n))"),
            "[1, 2]"
        );
        // Optional fold/build
        assert_eq!(
            norm_str("Optional/fold Natural (Some 1) Natural (\\x : Natural -> x) 0"),
            "1"
        );
        assert_eq!(
            norm_str("Optional/build Natural (λ(o : Type) → λ(s : Natural → o) → λ(n : o) → s 5)"),
            "Some 5"
        );
        // toMap sorts by key; empty needs the annotation
        assert_eq!(
            norm_str("toMap { foo = 1, bar = 2 }"),
            "[{ mapKey = \"bar\", mapValue = 2 }, { mapKey = \"foo\", mapValue = 1 }]"
        );
        assert_eq!(
            norm_str("toMap {=} : List { mapKey : Text, mapValue : Natural }"),
            "[] : List { mapKey : Text, mapValue : Natural }"
        );
        // `[] : List T` stays a list literal
        assert_eq!(norm_str("[] : List Natural"), "[] : List Natural");
        assert_eq!(norm_str("List/length Natural ([] : List Natural)"), "0");
        // Natural/subtract x y = max(0, y - x)
        assert_eq!(norm_str("Natural/subtract 3 10"), "7");
        assert_eq!(norm_str("Natural/subtract 3 2"), "0");
        assert_eq!(
            norm_str("\\x : Natural -> Natural/subtract 0 x"),
            "\\x : Natural -> x"
        );
    }

    #[test]
    fn free_name_resolution() {
        let ctx = Context::new();
        assert_eq!(norm_str("Natural"), "Natural");
        // `List Natural` reduces to the ListType value form
        let n = normalize(&ctx, &parse("List Natural"));
        assert!(matches!(&*n, Expr::ListType { .. }));
    }

    #[test]
    fn alpha_equivalence() {
        let a = parse("\\(x : Natural) -> x");
        let b = parse("\\(y : Natural) -> y");
        assert!(alpha_eq(&a, &b));

        // Binding structure differs: u1's x is bound to the inner lambda,
        // u2's x to the outer one — must NOT be alpha-equal
        let u1 = parse("\\(x : Natural) -> \\(x : Natural) -> x");
        let u2 = parse("\\(x : Natural) -> \\(y : Natural) -> x");
        assert!(!alpha_eq(&u1, &u2));
        let u3 = parse("\\(x : Natural) -> \\(y : Natural) -> y");
        assert!(alpha_eq(&u1, &u3));

        // Free vs bound
        let f1 = parse("\\(x : Natural) -> y");
        let f2 = parse("\\(x : Natural) -> z");
        assert!(!alpha_eq(&f1, &f2));

        // Doubles compare by binary encoding: NaN ≡ NaN, +0.0 ≢ -0.0
        assert!(alpha_eq(&parse("NaN"), &parse("NaN")));
        assert!(!alpha_eq(&parse("0.0"), &parse("-0.0")));
        assert!(alpha_eq(&parse("1.5"), &parse("1.5")));
    }

    /// The normalizer's central performance contract: normalizing an
    /// already-normal tree must hand back the same allocation, so a pass that
    /// changes nothing allocates nothing. `map_children` documents this; the
    /// arms that have their own logic have to honour it too.
    #[test]
    fn normalizing_a_normal_tree_shares_it() {
        let mut ctx = Context::new();
        crate::register_superset_builtins(&mut ctx);
        let cases = [
            // leaves and containers
            "1",
            "\"t\"",
            "{ a = 1 }",
            "{ a : Natural }",
            "< A : Natural | B >",
            "[ 1, 2 ]",
            "[] : List Natural",
            "Some 1",
            "None Natural",
            "\\(x : Natural) -> x",
            "forall (x : Type) -> x",
            // stuck applications and operators
            "f x",
            "f x y",
            "x + 1",
            "x - 1",
            "x * 1",
            "x / 1",
            "x % 1",
            "x ++ \"t\"",
            "x # [ 1 ]",
            "x == y",
            "x != y",
            "x < y",
            "x <= y",
            "x > y",
            "x >= y",
            "x && y",
            "x || y",
            "x /\\ y",
            "x //\\\\ y",
            "x // y",
            "x ? y",
            "x with a = 1",
            "x.(y)",
            "x.{ a }",
            "x.({ a : Natural })",
            "merge h u",
            "toMap r",
            "assert : x === y",
            "x : T",
            "if c then 1 else 2",
            "!x",
            "\"a${x}b\"",
        ];
        let rebuilt: Vec<&str> = cases
            .into_iter()
            .filter(|src| {
                let once = normalize(&ctx, &parse(src));
                !Rc::ptr_eq(&once, &normalize(&ctx, &once))
            })
            .collect();
        assert!(
            rebuilt.is_empty(),
            "rebuilt on the second pass: {:?}",
            rebuilt
        );
    }

    #[test]
    fn alpha_eq_agrees_with_alpha_normalize() {
        // The direct walker must decide exactly what comparing the
        // alpha-normalized trees decides, on every pair of these
        let cases = [
            "\\(x : Natural) -> x",
            "\\(y : Natural) -> y",
            "\\(x : Natural) -> \\(x : Natural) -> x",
            "\\(x : Natural) -> \\(y : Natural) -> x",
            "\\(x : Natural) -> \\(y : Natural) -> y",
            "\\(x : Natural) -> y",
            "\\(x : Natural) -> z",
            "\\(x : Natural) -> x@1",
            "\\(x : Natural) -> \\(y : Natural) -> x@1",
            "let x = 1 in x",
            "let y = 1 in y",
            "let x = 1 in let y = 2 in x + y",
            "let y = 1 in let x = 2 in y + x",
            "{ a = 1, b = 2 }",
            "{ b = 2, a = 1 }",
            "<a | b : Natural>",
            "<b : Natural | a>",
            "\\(x : Natural) -> { a = x }",
            "\\(y : Natural) -> { a = y }",
            "\\(f : Natural -> Natural) -> f 1",
            "\\(g : Natural -> Natural) -> g 1",
            "NaN",
            "0.0",
            "-0.0",
            "assert : 1 \u{2261} 1",
            "2020-01-01",
            "12:34:56",
            "+05:30",
            "0x\"00ff\"",
            "\"a\" ++ \"b\"",
            "\\(x : Natural) -> \"${x}\"",
            "\\(y : Natural) -> \"${y}\"",
        ];
        for a in cases {
            for b in cases {
                let pa = parse(a);
                let pb = parse(b);
                let expected = alpha_normalize(&pa) == alpha_normalize(&pb);
                assert_eq!(alpha_eq(&pa, &pb), expected, "alpha_eq({a}, {b})");
            }
        }
    }

    #[test]
    fn judgmental_equality() {
        let ctx = Context::new();
        let a = parse("let T = Natural in 1 : T");
        let b = parse("1 : Natural");
        assert!(judgmental_eq(&ctx, &a, &b));

        assert!(!judgmental_eq(&ctx, &parse("Natural"), &parse("Integer")));
        // Types that normalize to the same thing
        assert!(judgmental_eq(
            &ctx,
            &parse("(\\(a : Type) -> List a) Natural"),
            &parse("List Natural")
        ));
    }

    #[test]
    fn prefer_equivalent_arguments_collapse() {
        // `l₀ ≡ r` rule: judgmentally equal operands reduce to the left one.
        assert_eq!(
            norm_str("\\(x : { a : Bool }) -> x \u{2afd} x"),
            "\\x : { a : Bool } -> x"
        );
        assert_eq!(
            norm_str("\\(x : { a : Bool }) -> x \u{2afd} x \u{2afd} x"),
            "\\x : { a : Bool } -> x"
        );
        // Not equal: the merge stays stuck.
        assert_eq!(
            norm_str("\\(x : { a : Bool }) -> x \u{2afd} { a = True }"),
            "\\x : { a : Bool } -> x // { a = True }"
        );
    }

    #[test]
    fn substitution_edge_cases() {
        let ctx = Context::new();
        // Shadowing: inner binder hides the substituted name
        let n = norm_str("(\\(x : Natural) -> \\(x : Natural) -> x) 99");
        assert_eq!(n, "\\x : Natural -> x");

        // Substituted value used twice
        assert_eq!(norm_str("(\\(x : Natural) -> x + x) 21"), "42");

        // Free variable in the argument survives substitution under binders
        let n = normalize(&ctx, &parse("(\\(y : Natural) -> y) x"));
        assert!(matches!(&*n, Expr::Var { .. }));
    }

    /// `norm_str` with the superset builtins (`Map/*`, `duild/*`) registered
    fn norm_str_superset(s: &str) -> String {
        let mut ctx = Context::new();
        crate::register_superset_builtins(&mut ctx);
        format!("{}", normalize(&ctx, &parse(s)))
    }

    #[test]
    fn shift_moves_only_free_occurrences() {
        assert_eq!(format!("{}", shift(&parse("x"), 1, "x")), "x@1");
        assert_eq!(format!("{}", shift(&parse("x"), 0, "x")), "x");
        assert_eq!(format!("{}", shift(&parse("y"), 1, "x")), "y");
        // A binder hides its own body but not its declared type
        assert_eq!(
            format!("{}", shift(&parse("\\(x : Natural) -> x"), 1, "x")),
            "\\x : Natural -> x"
        );
        assert_eq!(
            format!("{}", shift(&parse("\\(x : x) -> x"), 1, "x")),
            "\\x : x@1 -> x"
        );
        assert_eq!(
            format!("{}", shift(&parse("\\(y : Natural) -> x"), 1, "x")),
            "\\y : Natural -> x@1"
        );
    }

    #[test]
    fn free_in_and_free_names() {
        assert!(!free_in(&parse("\\(x : Natural) -> x"), "x"));
        assert!(free_in(&parse("\\(y : Natural) -> x"), "x"));
        assert!(free_in(&parse("x@1"), "x"));
        assert!(!free_in(&parse("y"), "x"));
        // A let's value is outside the binder's scope, its body inside
        assert!(free_in(&parse("let x = x in 1"), "x"));
        assert!(!free_in(&parse("let x = 1 in x"), "x"));

        // `Natural` is still a free var at this point (builtins resolve during
        // normalization), so only the bound/unbound split is asserted here
        let names = free_names(&parse("\\(x : Natural) -> y + x"));
        assert!(names.iter().any(|n| n.as_ref() == "y"));
        assert!(!names.iter().any(|n| n.as_ref() == "x"));
        assert!(!free_names(&parse("\\(x : Natural) -> x"))
            .iter()
            .any(|n| n.as_ref() == "x"));
        // Each name appears once, however often it occurs
        assert_eq!(free_names(&parse("y + y")).len(), 1);
    }

    #[test]
    fn subst_decrements_outer_indices() {
        // `x@0` is the substituted occurrence; `x@1` is a different binder of
        // the same name further out, so it only decrements
        assert_eq!(
            format!("{}", subst(&parse("x@1 + x@0"), "x", &parse("a"))),
            "x + a"
        );
        // Under a same-name binder the outer index still reaches the
        // substitution, and the inner one is left alone
        assert_eq!(
            format!(
                "{}",
                subst(&parse("\\(x : Natural) -> x@1 + x@0"), "x", &parse("a"))
            ),
            "\\x : Natural -> a + x"
        );
        // A non-shadowing binder leaves the index alone
        assert_eq!(
            format!(
                "{}",
                subst(&parse("\\(y : Natural) -> x"), "x", &parse("a"))
            ),
            "\\y : Natural -> a"
        );
    }

    #[test]
    fn subst_does_not_shift_a_binder_annotation() {
        // The declared type is in scope of the OUTER binders, so the value
        // substituted into it must not be shifted past the binder being
        // rebuilt. Shifting it produced an out-of-scope index (`y@1`).
        let out = subst(&parse("\\(y : x) -> y"), "x", &parse("y"));
        assert_eq!(format!("{}", out), "\\y : y -> y");
        // Same for a let's value, which is also outside the binder's scope
        let out = subst(&parse("let y = x in y"), "x", &parse("y"));
        assert_eq!(format!("{}", out), "let y = y in y");
    }

    #[test]
    fn relink_points_vars_at_their_binder() {
        // A rebuilt tree has stale `def` links; relink re-resolves them by
        // name + de Bruijn index
        let node = relink(&parse("\\(x : Natural) -> \\(y : Natural) -> x"));
        let Expr::Lambda { body, .. } = &node else {
            panic!("expected a lambda")
        };
        let Expr::Lambda {
            binder: inner,
            body: var,
            ..
        } = &**body
        else {
            panic!("expected a lambda")
        };
        let Expr::Var { var: v, .. } = &**var else {
            panic!("expected a var")
        };
        let def = v.def.as_ref().expect("a bound var must be linked");
        assert_eq!(def.name.as_ref(), "x");
        assert!(!Rc::ptr_eq(def, inner), "`x` must link to the outer binder");

        // A free var stays free: imported expressions keep their free vars
        // unbound so the importer's binders never capture them
        let node = relink(&parse("\\(x : Natural) -> y"));
        let Expr::Lambda { body, .. } = &node else {
            panic!("expected a lambda")
        };
        let Expr::Var { var: v, .. } = &**body else {
            panic!("expected a var")
        };
        assert!(v.def.is_none());

        // Deep same-name binder chain: `x@(N-1)` must link to the OUTERMOST
        // binder, and relink must not scan the whole stack per var (O(depth^2))
        let depth = 100;
        let src = format!(
            "{}x@{}",
            "\\(x : Natural) -> ".repeat(depth),
            depth - 1
        );
        let node = relink(&parse(&src));
        let mut cur = &node;
        for _ in 0..depth {
            let Expr::Lambda { body, .. } = cur else {
                panic!("expected a lambda")
            };
            cur = body;
        }
        let Expr::Var { var: v, .. } = cur else {
            panic!("expected a var")
        };
        let def = v.def.as_ref().expect("a bound var must be linked");
        let Expr::Lambda { binder: outermost, .. } = &node else {
            panic!("expected a lambda")
        };
        assert!(Rc::ptr_eq(def, outermost));
    }

    #[test]
    fn natural_division_and_modulo() {
        assert_eq!(norm_str("7 / 2"), "3");
        assert_eq!(norm_str("7 % 2"), "1");
        // Division by zero has no value: the node stays stuck rather than
        // reducing to a wrong answer
        assert_eq!(norm_str("1 / 0"), "1 / 0");
        assert_eq!(norm_str("1 % 0"), "1 % 0");
        // Stuck on a non-literal operand
        assert_eq!(
            norm_str("\\(x : Natural) -> x / 2"),
            "\\x : Natural -> x / 2"
        );
    }

    #[test]
    fn natural_comparisons() {
        assert_eq!(norm_str("1 <= 1"), "True");
        assert_eq!(norm_str("2 <= 1"), "False");
        assert_eq!(norm_str("2 > 1"), "True");
        assert_eq!(norm_str("1 > 2"), "False");
        assert_eq!(norm_str("1 >= 1"), "True");
        assert_eq!(norm_str("1 >= 2"), "False");
        // Stuck on a non-literal operand
        assert_eq!(
            norm_str("\\(x : Natural) -> x <= 2"),
            "\\x : Natural -> x <= 2"
        );
        // `<` cannot be written in source yet: the parser reads a leading `<`
        // as a union type, so `1 < 2` fails to parse. Build the node directly.
        let less = |l: &str, r: &str| {
            let ctx = Context::new();
            let node = Rc::new(Expr::Less {
                left: parse(l),
                right: parse(r),
                sloc: SLoc::unknown(),
            });
            format!("{}", normalize(&ctx, &node))
        };
        assert_eq!(less("1", "2"), "True");
        assert_eq!(less("2", "1"), "False");
    }

    #[test]
    fn nat_binop_leaves_undefined_results_stuck() {
        let ctx = Context::new();
        let div = |l: &str, r: &str| {
            let node = Rc::new(Expr::Divide {
                left: parse(l),
                right: parse(r),
                sloc: SLoc::unknown(),
            });
            let Expr::Divide { left, right, .. } = &*node else {
                unreachable!()
            };
            nat_binop(
                &ctx,
                &node,
                left,
                right,
                SLoc::unknown(),
                u64::checked_div,
                |left, right, sloc| Expr::Divide { left, right, sloc },
            )
        };
        assert_eq!(format!("{}", div("7", "2")), "3");
        assert_eq!(format!("{}", div("7", "0")), "7 / 0");
    }

    #[test]
    fn projection_by_type() {
        assert_eq!(norm_str("{ a = 1, b = 2 }.({ a : Natural })"), "{ a = 1 }");
        assert_eq!(
            norm_str("{ a = 1, b = 2 }.({ a : Natural, b : Natural })"),
            "{ a = 1, b = 2 }"
        );
        // A non-record-type selector stays stuck
        assert_eq!(
            norm_str("\\(r : { a : Natural }) -> r.(Natural)"),
            "\\r : { a : Natural } -> r.(Natural)"
        );
    }

    #[test]
    fn field_modification_descends_into_optional() {
        assert_eq!(norm_str("(Some { a = 1 }) with ?.a = 2"), "Some { a = 2 }");
        // `?` on `None` is a no-op
        assert_eq!(
            norm_str("(None { a : Natural }) with ?.a = 2"),
            "None { a : Natural }"
        );
        // A nested path creates the intermediate records
        assert_eq!(norm_str("{=} with a.b = 1"), "{ a = { b = 1 } }");
    }

    #[test]
    fn datetime_projection() {
        // A subset of the fields yields the record of parts
        assert_eq!(
            norm_str("(2020-01-01T12:34:56+00:00).{ date, time }"),
            "{ date = 2020-01-01, time = 12:34:56 }"
        );
        // The full field set is a no-op
        assert_eq!(
            norm_str("(2020-01-01T12:34:56+00:00).{ date, time, timeZone }"),
            "2020-01-01T12:34:56+00:00"
        );
    }

    #[test]
    fn datetime_record_splits_and_rejects() {
        let sloc = SLoc::unknown();
        let parts = datetime_record("2020-01-01T12:34:56+00:00", &sloc).expect("valid literal");
        let names: Vec<&str> = parts.iter().map(|(k, _)| k.as_ref()).collect();
        assert_eq!(names, vec!["date", "time", "timeZone"]);
        // Fractional seconds stay in the time part
        let parts = datetime_record("2020-01-01T12:34:56.789", &sloc).expect("valid literal");
        assert_eq!(parts.len(), 2);
        assert_eq!(format!("{}", parts[1].1), "12:34:56.789");
        // Malformed: too short, no `T`, empty fraction
        assert!(datetime_record("2020-01-01", &sloc).is_none());
        assert!(datetime_record("2020-01-01 12:34:56", &sloc).is_none());
        assert!(datetime_record("2020-01-01T12:34:56.", &sloc).is_none());
    }

    #[test]
    fn map_values() {
        assert_eq!(norm_str_superset("Map/empty Text Natural"), "<map >");
        assert_eq!(
            norm_str_superset("Map/insert Text Natural (Map/empty Text Natural) \"a\" 1"),
            "<map \"a\" = 1>"
        );
        assert_eq!(
            norm_str_superset(
                "Map/size Text Natural (Map/insert Text Natural (Map/empty Text Natural) \"a\" 1)"
            ),
            "1"
        );
        // A missing key is `None`; `Map/lookup` on a present key builds a
        // malformed `Some` (see the report), so it is not asserted here
        assert_eq!(
            norm_str_superset("Map/lookup Text Natural (Map/empty Text Natural) \"a\""),
            "None Natural"
        );
        assert_eq!(
            norm_str_superset("Map/toList Text Natural (Map/insert Text Natural (Map/empty Text Natural) \"a\" 1)"),
            "[{ mapKey = \"a\", mapValue = 1 }]"
        );
        // A map is a normal form: its values are normalized in place
        assert_eq!(
            norm_str_superset("Map/insert Text Natural (Map/empty Text Natural) \"a\" (1 + 1)"),
            "<map \"a\" = 2>"
        );
    }

    #[test]
    fn assert_and_equivalence_stay_stuck() {
        // `assert` is not a reduction: its children normalize, the node stays
        assert_eq!(norm_str("assert : 1 ≡ 1"), "assert : 1 ≡ 1");
        assert_eq!(norm_str("assert : (1 + 1) ≡ 2"), "assert : 2 ≡ 2");
        assert_eq!(norm_str("Natural ≡ Natural"), "Natural ≡ Natural");
        // An unresolved import alternative stays as written
        assert_eq!(norm_str("./a.dhall ? ./b.dhall"), "./a.dhall ? ./b.dhall");
    }

    #[test]
    fn merge_fields_overlaps_and_appends() {
        let nat = |v: u64| {
            Rc::new(Expr::Natural {
                value: v,
                sloc: SLoc::unknown(),
            })
        };
        let left = vec![(Rc::from("a"), nat(1)), (Rc::from("b"), nat(2))];
        let right = vec![(Rc::from("b"), nat(20)), (Rc::from("c"), nat(30))];
        // Right wins on a clash, new keys append
        let out = merge_fields(&left, &right, &mut |_, r| Some(Rc::clone(r)))
            .expect("no overlap failure");
        let printed: Vec<String> = out.iter().map(|(k, v)| format!("{k}={v}")).collect();
        assert_eq!(
            printed,
            vec![
                String::from("a=1"),
                String::from("b=20"),
                String::from("c=30")
            ]
        );
        // `None` from `overlap` fails the whole merge
        let left = vec![(Rc::from("a"), nat(1))];
        let right = vec![(Rc::from("a"), nat(2))];
        assert!(merge_fields(&left, &right, &mut |_, _| None).is_none());
        // Sorted inputs merge-join in sorted order, interleaved keys included
        let left = vec![(Rc::from("a"), nat(1)), (Rc::from("c"), nat(3))];
        let right = vec![(Rc::from("b"), nat(2)), (Rc::from("d"), nat(4))];
        let out = merge_fields(&left, &right, &mut |_, r| Some(Rc::clone(r)))
            .expect("no overlap failure");
        let printed: Vec<String> = out.iter().map(|(k, v)| format!("{k}={v}")).collect();
        assert_eq!(
            printed,
            vec![
                String::from("a=1"),
                String::from("b=2"),
                String::from("c=3"),
                String::from("d=4")
            ]
        );
        // Unsorted input falls back to the find-per-field path
        let left = vec![(Rc::from("b"), nat(2)), (Rc::from("a"), nat(1))];
        let right = vec![(Rc::from("a"), nat(10))];
        let out = merge_fields(&left, &right, &mut |_, r| Some(Rc::clone(r)))
            .expect("no overlap failure");
        let printed: Vec<String> = out.iter().map(|(k, v)| format!("{k}={v}")).collect();
        assert_eq!(printed, vec![String::from("b=2"), String::from("a=10")]);
    }

    #[test]
    fn strictly_sorted_detects_normal_form() {
        let f =
            |ks: &[&str]| -> Vec<(Rc<str>, u64)> { ks.iter().map(|k| (Rc::from(*k), 0)).collect() };
        assert!(strictly_sorted(&f(&[])));
        assert!(strictly_sorted(&f(&["a"])));
        assert!(strictly_sorted(&f(&["a", "b"])));
        assert!(!strictly_sorted(&f(&["b", "a"])));
        assert!(!strictly_sorted(&f(&["a", "a"])));
    }

    #[test]
    fn push_part_merges_adjacent_text() {
        let mut out: Vec<InterpolationPart> = Vec::new();
        push_part(&mut out, InterpolationPart::Text(Rc::from("a")));
        push_part(&mut out, InterpolationPart::Text(Rc::from("b")));
        assert_eq!(out.len(), 1);
        assert!(matches!(&out[0], InterpolationPart::Text(s) if s.as_ref() == "ab"));
        // An empty chunk is dropped
        push_part(&mut out, InterpolationPart::Text(Rc::from("")));
        assert_eq!(out.len(), 1);
        // An expression part starts a new chunk
        push_part(&mut out, InterpolationPart::Expr(parse("x")));
        push_part(&mut out, InterpolationPart::Text(Rc::from("c")));
        assert_eq!(out.len(), 3);
    }
}
