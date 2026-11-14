//! Evaluation: shifting, substitution, alpha-equivalence, normalization.
//! Variables use name-based de Bruijn: `V(x, n)` counts intervening same-name
//! binders; parsed vars have index 0. Subst/normalize rebuild binders, so
//! `Var.def` links are only intact in parse trees.

use alloc::rc::Rc;
use alloc::vec::Vec;

#[cfg(not(feature = "std"))]
use alloc::format;
#[cfg(not(feature = "std"))]
use alloc::string::ToString;

use hashbrown::HashMap;

use crate::ast::{Expr, InterpolationPart, Node, Var, VarDef};
use crate::Context;
use crate::SLoc;

// Free variable test

/// Does `node` contain a free occurrence of `name` (`V(name, i)` with
/// `i >= same-name binders passed`)?
pub fn free_in(node: &Node, name: &str) -> bool {
    fn go(node: &Node, name: &str, depth: usize) -> bool {
        match &node.expr {
            Expr::Var(v) => v.name.as_ref() == name && v.index >= depth,
            Expr::Lambda { binder, body } => {
                if let Some(t) = &binder.declared_type {
                    if go(t, name, depth) {
                        return true;
                    }
                }
                let d = depth + usize::from(binder.name.as_ref() == name);
                go(body, name, d)
            }
            Expr::Forall { binder, body } => {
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
/// the walk stopped early. Allocation-free: every tree pass goes through here,
/// and building a `Vec` per node dominated the profiles.
fn any_child<'a>(expr: &'a Expr, f: &mut impl FnMut(&'a Node) -> bool) -> bool {
    match expr {
        Expr::Natural(_)
        | Expr::Integer(_)
        | Expr::Double(_)
        | Expr::Bool(_)
        | Expr::Text(_)
        | Expr::Bytes(_)
        | Expr::TimeLit(_)
        | Expr::DateLit(_)
        | Expr::TimeZoneLit(_)
        | Expr::DateTimeLit(_)
        | Expr::BytesType
        | Expr::TimeType
        | Expr::DateType
        | Expr::TimeZoneType
        | Expr::Var(_)
        | Expr::Builtin(_)
        | Expr::NaturalType
        | Expr::IntegerType
        | Expr::DoubleType
        | Expr::BoolType
        | Expr::TextType
        | Expr::TypeType
        | Expr::KindType
        | Expr::SortType
        | Expr::EmptyRecord
        | Expr::Import(_) => false,
        // Map values are terms too: tree passes must see inside the leaf
        Expr::Map(m) => m.iter_refs().into_iter().any(|(_, v)| f(v.as_ref())),
        Expr::Lambda { binder, body } => {
            if let Some(t) = &binder.declared_type {
                if f(t) {
                    return true;
                }
            }
            f(body)
        }
        Expr::Forall { binder, body } => {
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
        } => {
            if let Some(t) = &binder.declared_type {
                if f(t) {
                    return true;
                }
            }
            f(value) || f(body)
        }
        Expr::App { func, arg } => f(func) || f(arg),
        Expr::If {
            condition,
            then_branch,
            else_branch,
        } => f(condition) || f(then_branch) || f(else_branch),
        Expr::Annot {
            expr,
            type_annotation,
        }
        | Expr::Assert {
            expr,
            type_annotation,
        } => f(expr) || f(type_annotation),
        Expr::AssertEquiv { left, right }
        | Expr::Combine { left, right }
        | Expr::CombineTypes { left, right }
        | Expr::TypeEquiv { left, right }
        | Expr::Prefer { left, right }
        | Expr::ListAppend {
            list: left,
            element: right,
        }
        | Expr::TypeApp {
            tycon: left,
            arg: right,
        }
        | Expr::And(left, right)
        | Expr::Or(left, right)
        | Expr::Equal(left, right)
        | Expr::NotEqual(left, right)
        | Expr::Less(left, right)
        | Expr::LessOrEqual(left, right)
        | Expr::Greater(left, right)
        | Expr::GreaterOrEqual(left, right)
        | Expr::Add(left, right)
        | Expr::Subtract(left, right)
        | Expr::Multiply(left, right)
        | Expr::Divide(left, right)
        | Expr::Modulo(left, right)
        | Expr::TextConcat(left, right)
        | Expr::ImportAlt { left, right } => f(left) || f(right),
        Expr::Not(e) | Expr::OptionalSome(e) | Expr::OptionalNone(e) | Expr::EmptyList(e) => f(e),
        Expr::Merge {
            handlers,
            union,
            annot,
        } => f(handlers) || f(union) || annot.as_ref().is_some_and(|a| f(a)),
        Expr::ToMap { record, annot } => f(record) || annot.as_ref().is_some_and(|a| f(a)),
        Expr::Record(fields) | Expr::RecordType(fields) => fields.iter().any(|(_, v)| f(v)),
        Expr::UnionType(fields) => fields.iter().any(|(_, v)| v.as_ref().is_some_and(|v| f(v))),
        Expr::FieldAccess { record, .. } | Expr::ProjectByLabels { record, .. } => f(record),
        Expr::ProjectByType { record, selector } => f(record) || f(selector),
        Expr::FieldModification { record, value, .. } => f(record) || f(value),
        Expr::ListLiteral(elements) => elements.iter().any(|e| f(e)),
        Expr::ListType(e) | Expr::OptionalType(e) => f(e),
        Expr::UnionLiteral {
            value, union_type, ..
        } => f(union_type) || value.as_ref().is_some_and(|v| f(v)),
        Expr::InterpolatedText(parts) => {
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

// Shifting

/// All names occurring free in `node` (same depth rule as `free_in`).
fn free_names(node: &Node) -> Vec<Rc<str>> {
    fn go(node: &Node, binders: &mut Vec<Rc<str>>, out: &mut Vec<Rc<str>>) {
        match &node.expr {
            Expr::Var(v) => {
                let same = binders
                    .iter()
                    .filter(|b| b.as_ref() == v.name.as_ref())
                    .count();
                if v.index >= same && !out.iter().any(|n| n.as_ref() == v.name.as_ref()) {
                    out.push(v.name.clone());
                }
            }
            Expr::Lambda { binder, body } => {
                if let Some(t) = &binder.declared_type {
                    go(t, binders, out);
                }
                binders.push(binder.name.clone());
                go(body, binders, out);
                binders.pop();
            }
            Expr::Forall { binder, body } => {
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
pub fn shift(node: &Node, d: usize, name: &str) -> Node {
    if d == 0 || !free_in(node, name) {
        return node.clone();
    }
    fn go(node: &Node, d: usize, name: &str, depth: usize) -> Node {
        let sloc = node.sloc.clone();
        match &node.expr {
            Expr::Var(v) => {
                if v.name.as_ref() == name && v.index >= depth {
                    Node::new(Expr::Var(v.clone().shifted(d)), sloc)
                } else {
                    node.clone()
                }
            }
            Expr::Lambda { binder, body } => {
                let b = rebuild_binder(binder, |t| Rc::new(go(t, d, name, depth)));
                let nd = depth + usize::from(binder.name.as_ref() == name);
                Node::new(
                    Expr::Lambda {
                        binder: b,
                        body: Rc::new(go(body, d, name, nd)),
                    },
                    sloc,
                )
            }
            Expr::Forall { binder, body } => {
                let b = rebuild_binder(binder, |t| Rc::new(go(t, d, name, depth)));
                let nd = depth + usize::from(binder.name.as_ref() == name);
                Node::new(
                    Expr::Forall {
                        binder: b,
                        body: Rc::new(go(body, d, name, nd)),
                    },
                    sloc,
                )
            }
            Expr::Let {
                binder,
                value,
                body,
            } => {
                let v2 = Rc::new(go(value, d, name, depth));
                let b = rebuild_let_binder(binder, v2.clone(), |t| Rc::new(go(t, d, name, depth)));
                let nd = depth + usize::from(binder.name.as_ref() == name);
                Node::new(
                    Expr::Let {
                        binder: b,
                        value: v2,
                        body: Rc::new(go(body, d, name, nd)),
                    },
                    sloc,
                )
            }
            other => match map_children(other, &mut |c| Rc::new(go(c, d, name, depth))) {
                Some(e) => Node::new(e, sloc),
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

/// Substitute `value` for free `V(name, 0)` occurrences in `node` (beta).
/// References past the substituted binder (`V(name, i > 0)`) decrement.
pub fn subst(node: &Node, name: &str, value: &Node) -> Node {
    // Names free in `value`, computed once: shifting preserves the free-name
    // set (indices only grow), so a binder named `n` needs `value` shifted
    // iff `n` is in this set — an O(1) check instead of a `free_in` walk per
    // binder.
    let free = free_names(value);
    // `depth` counts the same-name binders crossed so far, so the target is
    // `V(name, depth)` rather than `V(name, 0)`. A binder named `name` hides
    // index `depth` but not the outer occurrences that `x@n` still reaches:
    // `(\(x : T) -> \(x : T) -> x@1) a b` must substitute `a` for `x@1`.
    fn go(node: &Node, name: &str, value: &Node, free: &[Rc<str>], depth: usize) -> Node {
        let sloc = node.sloc.clone();
        // shift `value` under a non-shadowing binder iff its name is free in it
        let under = |binder_name: &Rc<str>| {
            if free.iter().any(|n| n.as_ref() == binder_name.as_ref()) {
                shift(value, 1, binder_name)
            } else {
                value.clone()
            }
        };
        match &node.expr {
            Expr::Var(v) => {
                if v.name.as_ref() != name || v.index < depth {
                    node.clone()
                } else if v.index == depth {
                    value.clone()
                } else {
                    Node::new(
                        Var {
                            name: v.name.clone(),
                            index: v.index - 1,
                            def: v.def.clone(),
                        }
                        .into_expr(),
                        sloc,
                    )
                }
            }
            Expr::Lambda { binder, body } => {
                if binder.name.as_ref() == name {
                    // The binder shadows index `depth`; the body still sees the
                    // outer `name` one index further out.
                    let b = rebuild_binder(binder, |t| Rc::new(go(t, name, value, free, depth)));
                    let shifted = under(&binder.name);
                    Node::new(
                        Expr::Lambda {
                            binder: b,
                            body: Rc::new(go(body, name, &shifted, free, depth + 1)),
                        },
                        sloc,
                    )
                } else {
                    let shifted = under(&binder.name);
                    let b = rebuild_binder(binder, |t| Rc::new(go(t, name, &shifted, free, depth)));
                    Node::new(
                        Expr::Lambda {
                            binder: b,
                            body: Rc::new(go(body, name, &shifted, free, depth)),
                        },
                        sloc,
                    )
                }
            }
            Expr::Forall { binder, body } => {
                if binder.name.as_ref() == name {
                    let b = rebuild_binder(binder, |t| Rc::new(go(t, name, value, free, depth)));
                    let shifted = under(&binder.name);
                    Node::new(
                        Expr::Forall {
                            binder: b,
                            body: Rc::new(go(body, name, &shifted, free, depth + 1)),
                        },
                        sloc,
                    )
                } else {
                    let shifted = under(&binder.name);
                    let b = rebuild_binder(binder, |t| Rc::new(go(t, name, &shifted, free, depth)));
                    Node::new(
                        Expr::Forall {
                            binder: b,
                            body: Rc::new(go(body, name, &shifted, free, depth)),
                        },
                        sloc,
                    )
                }
            }
            Expr::Let {
                binder,
                value: let_value,
                body,
            } => {
                if binder.name.as_ref() == name {
                    let v2 = Rc::new(go(let_value, name, value, free, depth));
                    let b = rebuild_let_binder(binder, v2.clone(), |t| {
                        Rc::new(go(t, name, value, free, depth))
                    });
                    let shifted = under(&binder.name);
                    Node::new(
                        Expr::Let {
                            binder: b,
                            value: v2,
                            body: Rc::new(go(body, name, &shifted, free, depth + 1)),
                        },
                        sloc,
                    )
                } else {
                    let shifted = under(&binder.name);
                    let v2 = Rc::new(go(let_value, name, &shifted, free, depth));
                    let b = rebuild_let_binder(binder, v2.clone(), |t| {
                        Rc::new(go(t, name, &shifted, free, depth))
                    });
                    Node::new(
                        Expr::Let {
                            binder: b,
                            value: v2,
                            body: Rc::new(go(body, name, &shifted, free, depth)),
                        },
                        sloc,
                    )
                }
            }
            other => match map_children(other, &mut |c| Rc::new(go(c, name, value, free, depth))) {
                Some(e) => Node::new(e, sloc),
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
    value: Option<Rc<Node>>,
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
    node: &Node,
    index: &HashMap<Rc<str>, Vec<usize>>,
    limit: usize,
    used: &mut [bool],
) {
    fn go(
        node: &Node,
        index: &HashMap<Rc<str>, Vec<usize>>,
        limit: usize,
        pushed: &mut Vec<Rc<str>>,
        used: &mut [bool],
    ) {
        match &node.expr {
            Expr::Var(v) => {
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
            Expr::Lambda { binder, body } => {
                if let Some(t) = &binder.declared_type {
                    go(t, index, limit, pushed, used);
                }
                pushed.push(binder.name.clone());
                go(body, index, limit, pushed, used);
                pushed.pop();
            }
            Expr::Forall { binder, body } => {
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
fn subst_many(node: &Rc<Node>, bindings: &[LetBinding]) -> Rc<Node> {
    let index = chain_index(&bindings.iter().map(|b| b.name.clone()).collect::<Vec<_>>());
    go_many(node, bindings, &index, &mut Vec::new(), false)
}

/// `force` disables sharing below a binder that was itself rebuilt: the vars
/// under it carry `def` pointers to the old binder, so they must be re-pointed
/// even when their own expression is unchanged.
fn go_many(
    node: &Rc<Node>,
    bindings: &[LetBinding],
    index: &HashMap<Rc<str>, Vec<usize>>,
    pushed: &mut Vec<Rc<str>>,
    force: bool,
) -> Rc<Node> {
    let sloc = node.sloc.clone();
    match &node.expr {
        Expr::Var(v) => {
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
                Rc::new(Node::new(
                    Var {
                        name: v.name.clone(),
                        index: v.index - count,
                        def: v.def.clone(),
                    }
                    .into_expr(),
                    sloc,
                ))
            }
        }
        Expr::Lambda { binder, body } => {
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
            Rc::new(Node::new(
                Expr::Lambda {
                    binder: b,
                    body: nb,
                },
                sloc,
            ))
        }
        Expr::Forall { binder, body } => {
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
            Rc::new(Node::new(
                Expr::Forall {
                    binder: b,
                    body: nb,
                },
                sloc,
            ))
        }
        Expr::Let {
            binder,
            value,
            body,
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
            Rc::new(Node::new(
                Expr::Let {
                    binder: b,
                    value: nv,
                    body: nb,
                },
                sloc,
            ))
        }
        other => {
            let mapped = map_children(other, &mut |c| go_many(c, bindings, index, pushed, force));
            match mapped {
                Some(e) => Rc::new(Node::new(e, sloc)),
                None if force => Rc::new(Node::new(other.clone(), sloc)),
                None => Rc::clone(node),
            }
        }
    }
}

/// Re-link `Var.def` pointers to the enclosing binder (tree-rebuilding passes
/// leave them stale); re-resolved by name + de Bruijn index, like the parser.
pub fn relink(node: &Node) -> Node {
    fn go(node: &Node, binders: &[Rc<VarDef>]) -> Node {
        let sloc = node.sloc.clone();
        match &node.expr {
            Expr::Var(v) => {
                // Only re-link vars that already had a def (stale after a
                // tree-rebuilding pass). A var that was FREE must stay free:
                // imported expressions keep their free vars unbound so the
                // importer's binders never capture them.
                if v.def.is_none() {
                    return node.clone();
                }
                let mut same = 0;
                for b in binders.iter().rev() {
                    if b.name == v.name {
                        if same == v.index {
                            return Node::new(
                                Var {
                                    name: v.name.clone(),
                                    index: v.index,
                                    def: Some(b.clone()),
                                }
                                .into_expr(),
                                sloc,
                            );
                        }
                        same += 1;
                    }
                }
                node.clone()
            }
            Expr::Lambda { binder, body } => {
                // the binder's annotation is in scope of the OUTER binders
                let b = rebuild_binder(binder, |t| Rc::new(go(t, binders)));
                let mut bs = binders.to_vec();
                bs.push(b.clone());
                Node::new(
                    Expr::Lambda {
                        binder: b.clone(),
                        body: Rc::new(go(body, &bs)),
                    },
                    sloc,
                )
            }
            Expr::Forall { binder, body } => {
                let b = rebuild_binder(binder, |t| Rc::new(go(t, binders)));
                let mut bs = binders.to_vec();
                bs.push(b.clone());
                Node::new(
                    Expr::Forall {
                        binder: b.clone(),
                        body: Rc::new(go(body, &bs)),
                    },
                    sloc,
                )
            }
            Expr::Let {
                binder,
                value,
                body,
            } => {
                // the let binder is in scope in the body only; its annotation
                // sees the outer binders
                let b = rebuild_binder(binder, |t| Rc::new(go(t, binders)));
                let v2 = Rc::new(go(value, binders));
                let mut bs = binders.to_vec();
                bs.push(b.clone());
                Node::new(
                    Expr::Let {
                        binder: b.clone(),
                        value: v2,
                        body: Rc::new(go(body, &bs)),
                    },
                    sloc,
                )
            }
            other => match map_children(other, &mut |c| Rc::new(go(c, binders))) {
                Some(e) => Node::new(e, sloc),
                None => node.clone(),
            },
        }
    }
    go(node, &[])
}

// Alpha normalization / equivalence

/// Alpha-normalize: binders become `_`, vars become pure de Bruijn positions.
/// Free vars keep their names.
pub fn alpha_normalize(node: &Node) -> Node {
    fn go(node: &Node, binders: &[Rc<str>]) -> Node {
        // Locations are scrubbed so that derived structural equality of two
        // alpha-normalized terms is exactly alpha-equivalence.
        let sloc = SLoc::unknown();
        match &node.expr {
            Expr::Var(v) => {
                // Locate the binder positionally: scan from the innermost,
                // counting same-name binders until reaching this var's index.
                let mut same = 0;
                for (pos, b) in binders.iter().rev().enumerate() {
                    if b.as_ref() == v.name.as_ref() {
                        if same == v.index {
                            return Node::new(
                                Var {
                                    name: Rc::from("_"),
                                    index: pos,
                                    def: None,
                                }
                                .into_expr(),
                                sloc,
                            );
                        }
                        same += 1;
                    }
                }
                // Free variable: keep name and index, scrub location and
                // the def pointer so the result compares structurally
                Node::new(
                    Var {
                        name: v.name.clone(),
                        index: v.index,
                        def: None,
                    }
                    .into_expr(),
                    sloc,
                )
            }
            Expr::Lambda { binder, body } => {
                let b = anon_binder(binder, |t| Rc::new(go(t, binders)));
                let mut bs = binders.to_vec();
                bs.push(binder.name.clone());
                let body = go(body, &bs);
                Node::new(
                    Expr::Lambda {
                        binder: b,
                        body: Rc::new(body),
                    },
                    sloc,
                )
            }
            Expr::Forall { binder, body } => {
                let b = anon_binder(binder, |t| Rc::new(go(t, binders)));
                let mut bs = binders.to_vec();
                bs.push(binder.name.clone());
                let body = go(body, &bs);
                Node::new(
                    Expr::Forall {
                        binder: b,
                        body: Rc::new(body),
                    },
                    sloc,
                )
            }
            Expr::Let {
                binder,
                value,
                body,
            } => {
                let v2 = Rc::new(go(value, binders));
                let b = anon_let_binder(binder, v2.clone(), |t| Rc::new(go(t, binders)));
                let mut bs = binders.to_vec();
                bs.push(binder.name.clone());
                let body = go(body, &bs);
                Node::new(
                    Expr::Let {
                        binder: b,
                        value: v2,
                        body: Rc::new(body),
                    },
                    sloc,
                )
            }
            // Locations are scrubbed here, so an unchanged child set still
            // needs a fresh node carrying the scrubbed location
            other => Node::new(
                map_children(other, &mut |c| Rc::new(go(c, binders)))
                    .unwrap_or_else(|| other.clone()),
                sloc,
            ),
        }
    }
    go(node, &[])
}

/// Rebuild a binder as anonymous (`_`) with an unknown location, for
/// alpha-normalization.
fn anon_binder<F: Fn(&Rc<Node>) -> Rc<Node>>(binder: &Rc<VarDef>, f: F) -> Rc<VarDef> {
    remap_binder(
        binder,
        Rc::from("_"),
        SLoc::unknown(),
        binder.value.clone(),
        f,
    )
}

/// `anon_binder` with a fresh bound value.
fn anon_let_binder<F: Fn(&Rc<Node>) -> Rc<Node>>(
    binder: &Rc<VarDef>,
    value: Rc<Node>,
    f: F,
) -> Rc<VarDef> {
    remap_binder(binder, Rc::from("_"), SLoc::unknown(), Some(value), f)
}

/// Are two terms alpha-equivalent? (`NaN ≡ NaN`: doubles compare by bits.)
/// alpha_normalize scrubs slocs/defs, so structural equality suffices.
pub fn alpha_eq(a: &Node, b: &Node) -> bool {
    alpha_normalize(a) == alpha_normalize(b)
}

/// Judgmental equality: normalize both sides, then compare up to alpha.
pub fn judgmental_eq(ctx: &Context, a: &Rc<Node>, b: &Rc<Node>) -> bool {
    alpha_eq(&normalize(ctx, a), &normalize(ctx, b))
}

// Normalization

/// The builtin an application spine is headed by, if any (the head may be a
/// free var resolving to a builtin).
fn spine_head_builtin(ctx: &Context, mut cur: &Node) -> Option<Rc<str>> {
    while let Expr::App { func, .. } = &cur.expr {
        cur = func;
    }
    match &cur.expr {
        Expr::Builtin(name) => Some(name.clone()),
        Expr::Var(v) if v.def.is_none() => match ctx.resolve_free_name(&v.name) {
            Some(Expr::Builtin(name)) => Some(name),
            _ => None,
        },
        _ => None,
    }
}

/// Does this expression contain a `fix`-headed application? Such subterms are
/// recursive and must not be unfolded under a binder (see `normalize`).
fn contains_fix_app(ctx: &Context, node: &Node) -> bool {
    if !ctx.builtins().has_fix() {
        return false;
    }
    // A `fix`-headed application is just a `fix` in the tree: the head of a
    // spine is itself a node, so walking the spine from every node (quadratic
    // in spine length) finds nothing the plain walk does not. `has_fix` is
    // true, so a free `fix` var resolves to the builtin.
    fn is_fix_head(node: &Node) -> bool {
        matches!(&node.expr, Expr::Builtin(name) if &**name == "fix")
            || matches!(&node.expr, Expr::Var(v) if v.def.is_none() && &*v.name == "fix")
    }
    fn go(node: &Node) -> bool {
        is_fix_head(node) || any_child(&node.expr, &mut go)
    }
    go(node)
}

/// Number of `normalize` entries on this thread, for tests that assert a
/// reduction does not re-traverse its arguments.
#[cfg(test)]
thread_local! {
    pub(crate) static NORM_CALLS: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// One application step `f a` (`f` normalized): union ctor, type former,
/// beta, or stuck app with the normalized arg.
fn apply_arg(ctx: &Context, f: Rc<Node>, arg: &Rc<Node>, sloc: &SLoc) -> Rc<Node> {
    apply_normal_arg(ctx, f, &normalize(ctx, arg), sloc)
}

/// `apply_arg` for an argument that is already normal. Callers that normalized
/// the argument themselves must use this: re-normalizing a stuck builtin
/// application costs a full traversal, and a chain of nested stuck builtins
/// would then double the work at every level (2^depth).
fn apply_normal_arg(ctx: &Context, f: Rc<Node>, arg: &Rc<Node>, sloc: &SLoc) -> Rc<Node> {
    // Union constructor application: `(<...>.k) v` is the union literal
    if let Expr::FieldAccess { record, field } = &f.expr {
        if let Expr::UnionType(variants) = &record.expr {
            if variants.iter().any(|(k, p)| k == field && p.is_some()) {
                return Rc::new(Node::new(
                    Expr::UnionLiteral {
                        constructor: field.clone(),
                        value: Some(arg.clone()),
                        union_type: record.clone(),
                    },
                    sloc.clone(),
                ));
            }
        }
    }
    match &f.expr {
        // Type formers applied to their argument are values
        Expr::Builtin(name) if &**name == "List" => {
            Rc::new(Node::new(Expr::ListType(arg.clone()), sloc.clone()))
        }
        Expr::Builtin(name) if &**name == "Optional" => {
            Rc::new(Node::new(Expr::OptionalType(arg.clone()), sloc.clone()))
        }
        Expr::Lambda { binder, body } => {
            let reduced = subst(body, &binder.name, arg);
            normalize(ctx, &Rc::new(reduced))
        }
        _ => Rc::new(Node::new(
            Expr::App {
                func: f,
                arg: arg.clone(),
            },
            sloc.clone(),
        )),
    }
}

/// Beta-normalize a node. Reductions: fully-applied builtins, beta, let-inlining,
/// projection, `if`/`with` on literals, record combine/prefer, text concat,
/// list append, arithmetic, booleans; free vars resolve to builtins.
pub fn normalize(ctx: &Context, node: &Rc<Node>) -> Rc<Node> {
    #[cfg(test)]
    NORM_CALLS.with(|c| c.set(c.get() + 1));
    let sloc = node.sloc.clone();
    match &node.expr {
        // Free name resolution
        Expr::Var(v) if v.def.is_none() => match ctx.resolve_free_name(&v.name) {
            Some(resolved) => Rc::new(Node::new(resolved, sloc)),
            None => Rc::clone(node),
        },

        // Application: walk the spine once, then either reduce a fully
        // applied builtin or apply the arguments to the normalized head
        // left to right (one spine walk per application chain, not one
        // per App node)
        Expr::App { .. } => {
            let mut raw_args: Vec<&Rc<Node>> = Vec::new();
            let mut head = node;
            while let Expr::App { func, arg } = &head.expr {
                raw_args.push(arg);
                head = func;
            }
            raw_args.reverse();
            let head_builtin = spine_head_builtin(ctx, head);
            if let Some(name) = &head_builtin {
                let arity = ctx.builtin_arity(name).unwrap_or(0);
                if raw_args.len() == arity {
                    // Fully applied builtin with eval semantics: reduce it
                    let args: Vec<Rc<Node>> = raw_args.iter().map(|a| normalize(ctx, a)).collect();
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
                } else if &**name == "fix" && raw_args.len() > arity {
                    // `fix A f x…` delta-reduces to `f (fix A f) x…`; the inner
                    // `fix A f` stays stuck, so recursion is driven by use
                    let fix_af = Node::app(
                        Node::app(
                            Node::new(Expr::Builtin(Rc::from("fix")), sloc.clone()),
                            (**raw_args[0]).clone(),
                            sloc.clone(),
                        ),
                        (**raw_args[1]).clone(),
                        sloc.clone(),
                    );
                    let mut term = Node::app((**raw_args[1]).clone(), fix_af, sloc.clone());
                    for extra in &raw_args[2..] {
                        term = Node::app(term, (***extra).clone(), sloc.clone());
                    }
                    return normalize(ctx, &Rc::new(term));
                }
            }
            // Normalize the head once, apply args left to right; an
            // over-applied builtin spine still reduces its full prefix
            let mut f = normalize(ctx, head);
            let mut spine: Option<(Rc<str>, usize)> = match &head_builtin {
                Some(name) if &**name != "fix" => {
                    let arity = ctx.builtin_arity(name).unwrap_or(0);
                    (raw_args.len() > arity).then(|| (name.clone(), arity))
                }
                _ => None,
            };
            let mut prefix: Vec<Rc<Node>> = Vec::new();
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
            f
        }

        // Let inlining: normalize the value once before substituting
        // (confluence); unused values stay dropped unnormalized (lazy).
        // The whole chain of nested `let`s is inlined in one traversal:
        // substituting one binding at a time copies the body once per
        // binding, which is quadratic in the length of the chain.
        Expr::Let { .. } => {
            let mut chain: Vec<(&Rc<VarDef>, &Rc<Node>)> = Vec::new();
            let mut cur = node;
            while let Expr::Let {
                binder,
                value,
                body,
            } = &cur.expr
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
        Expr::FieldAccess { record, field } => {
            let r = normalize(ctx, record);
            // Field selection distributes over record merge/prefer when one
            // operand is a record literal (standard rules)
            match &r.expr {
                // `t.{ ys… }.x` skips the inner projection: `t.{ x }`
                Expr::ProjectByLabels { record: inner, .. } => normalize(
                    ctx,
                    &Rc::new(Node::new(
                        Expr::ProjectByLabels {
                            record: inner.clone(),
                            fields: vec![field.clone()],
                        },
                        sloc,
                    )),
                ),
                Expr::Combine { left, right } | Expr::Prefer { left, right } => {
                    let op = |l: Rc<Node>, rr: Rc<Node>| -> Expr {
                        if matches!(&r.expr, Expr::Combine { .. }) {
                            Expr::Combine { left: l, right: rr }
                        } else {
                            Expr::Prefer { left: l, right: rr }
                        }
                    };
                    let l_fields = record_fields(&left.expr);
                    let r_fields = record_fields(&right.expr);
                    // left literal contains the field: keep only that field
                    // on the left — the result is already normal (the other
                    // side is abstract), so return it directly
                    if let Some(lf) = &l_fields {
                        if let Some((_, v)) = lf.iter().find(|(k, _)| k.as_ref() == field.as_ref())
                        {
                            let single = Rc::new(Node::new(
                                Expr::Record(vec![(field.clone(), v.clone())]),
                                sloc.clone(),
                            ));
                            return Rc::new(Node::new(
                                Expr::FieldAccess {
                                    record: Rc::new(Node::new(
                                        op(single, right.clone()),
                                        sloc.clone(),
                                    )),
                                    field: field.clone(),
                                },
                                sloc,
                            ));
                        }
                    }
                    // right literal contains the field
                    if let Some(rf) = &r_fields {
                        if let Some((_, v)) = rf.iter().find(|(k, _)| k.as_ref() == field.as_ref())
                        {
                            // prefer takes the right value directly
                            if matches!(&r.expr, Expr::Prefer { .. }) {
                                return v.clone();
                            }
                            // combine keeps only that field on the right
                            let single = Rc::new(Node::new(
                                Expr::Record(vec![(field.clone(), v.clone())]),
                                sloc.clone(),
                            ));
                            return Rc::new(Node::new(
                                Expr::FieldAccess {
                                    record: Rc::new(Node::new(
                                        op(left.clone(), single),
                                        sloc.clone(),
                                    )),
                                    field: field.clone(),
                                },
                                sloc,
                            ));
                        }
                    }
                    // Otherwise: if the left is a literal without the field,
                    // project into the right; else project into the left
                    let inner = if l_fields.is_some() { right } else { left };
                    normalize(
                        ctx,
                        &Rc::new(Node::new(
                            Expr::FieldAccess {
                                record: inner.clone(),
                                field: field.clone(),
                            },
                            sloc,
                        )),
                    )
                }
                Expr::Record(fields) | Expr::RecordType(fields) => {
                    match fields.iter().find(|(k, _)| k.as_ref() == field.as_ref()) {
                        Some((_, v)) => v.clone(),
                        None => Rc::new(Node::new(
                            Expr::FieldAccess {
                                record: r,
                                field: field.clone(),
                            },
                            sloc,
                        )),
                    }
                }
                // Selecting a bare alternative of a union type yields the
                // union literal directly (the constructor carries no payload)
                Expr::UnionType(variants)
                    if variants
                        .iter()
                        .any(|(k, p)| k.as_ref() == field.as_ref() && p.is_none()) =>
                {
                    Rc::new(Node::new(
                        Expr::UnionLiteral {
                            constructor: field.clone(),
                            value: None,
                            union_type: r,
                        },
                        sloc,
                    ))
                }
                _ => Rc::new(Node::new(
                    Expr::FieldAccess {
                        record: r,
                        field: field.clone(),
                    },
                    sloc,
                )),
            }
        }

        // Multi-field projection `r.{ xs… }`
        Expr::ProjectByLabels { record, fields } => {
            let r = normalize(ctx, record);
            match &r.expr {
                // timestamps are records: projecting a date-time literal by its
                // full field set is a no-op, a subset yields the record of parts
                Expr::DateTimeLit(raw) => {
                    let parts = datetime_record(raw, &sloc).unwrap();
                    let all_names: Vec<&Rc<str>> = parts.iter().map(|(k, _)| k).collect();
                    if fields.len() == parts.len() && fields.iter().all(|f| all_names.contains(&f))
                    {
                        return Rc::new(Node::new(Expr::DateTimeLit(raw.clone()), sloc));
                    }
                    let kept: Vec<(Rc<str>, Rc<Node>)> = parts
                        .into_iter()
                        .filter(|(k, _)| fields.iter().any(|f| f == k))
                        .collect();
                    if kept.is_empty() {
                        Rc::new(Node::new(Expr::EmptyRecord, sloc))
                    } else {
                        Rc::new(Node::new(Expr::Record(kept), sloc))
                    }
                }
                // projecting a record literal keeps the selected fields
                Expr::Record(rec_fields) => {
                    let kept: Vec<(Rc<str>, Rc<Node>)> = rec_fields
                        .iter()
                        .filter(|(k, _)| fields.iter().any(|f| f == k))
                        .cloned()
                        .collect();
                    if kept.is_empty() {
                        Rc::new(Node::new(Expr::EmptyRecord, sloc))
                    } else {
                        Rc::new(Node::new(Expr::Record(kept), sloc))
                    }
                }
                // skip an inner projection: `t.{ ys… }.{ xs… }` ⇥ `t.{ xs… }`
                Expr::ProjectByLabels { record: inner, .. } => normalize(
                    ctx,
                    &Rc::new(Node::new(
                        Expr::ProjectByLabels {
                            record: inner.clone(),
                            fields: fields.clone(),
                        },
                        sloc,
                    )),
                ),
                // distribute over a right-biased merge whose right operand is
                // a record literal: `l ⫽ { rs… }` projected by xs…
                Expr::Prefer { left, right } if record_fields(&right.expr).is_some() => {
                    let rs = record_fields(&right.expr).unwrap();
                    let ks: Vec<Rc<str>> = rs.iter().map(|(k, _)| k.clone()).collect();
                    let kept_r: Vec<Rc<str>> =
                        fields.iter().filter(|f| ks.contains(f)).cloned().collect();
                    let rest: Vec<Rc<str>> =
                        fields.iter().filter(|f| !ks.contains(f)).cloned().collect();
                    let proj_r = Rc::new(Node::new(
                        Expr::ProjectByLabels {
                            record: right.clone(),
                            fields: kept_r,
                        },
                        sloc.clone(),
                    ));
                    let proj_l = Rc::new(Node::new(
                        Expr::ProjectByLabels {
                            record: left.clone(),
                            fields: rest,
                        },
                        sloc.clone(),
                    ));
                    normalize(
                        ctx,
                        &Rc::new(Node::new(
                            Expr::Prefer {
                                left: proj_l,
                                right: proj_r,
                            },
                            sloc,
                        )),
                    )
                }
                _ => {
                    let mut sorted = fields.clone();
                    sorted.sort();
                    match sorted.len() {
                        0 => Rc::new(Node::new(Expr::EmptyRecord, sloc)),
                        1 => Rc::new(Node::new(
                            Expr::FieldAccess {
                                record: r,
                                field: sorted.pop().unwrap(),
                            },
                            sloc,
                        )),
                        _ => Rc::new(Node::new(
                            Expr::ProjectByLabels {
                                record: r,
                                fields: sorted,
                            },
                            sloc,
                        )),
                    }
                }
            }
        }

        // Projection by type: `r.(s)` selects the fields of the record type `s`
        Expr::ProjectByType { record, selector } => {
            let r = normalize(ctx, record);
            let s = normalize(ctx, selector);
            match &s.expr {
                Expr::RecordType(fields) => {
                    let names: Vec<Rc<str>> = fields.iter().map(|(k, _)| k.clone()).collect();
                    normalize(
                        ctx,
                        &Rc::new(Node::new(
                            Expr::ProjectByLabels {
                                record: r,
                                fields: names,
                            },
                            sloc,
                        )),
                    )
                }
                _ => Rc::new(Node::new(
                    Expr::ProjectByType {
                        record: r,
                        selector: s,
                    },
                    sloc,
                )),
            }
        }

        // toMap on a record literal: key-sorted list of { mapKey, mapValue }
        Expr::ToMap { record, annot } => {
            let r = normalize(ctx, record);
            let fields = record_fields(&r.expr);
            let reduced = match fields {
                Some(mut fields) => {
                    fields.sort_by(|a, b| a.0.cmp(&b.0));
                    if fields.is_empty() {
                        // Only an annotated empty record can produce a value;
                        // `EmptyList` carries the element type, so unwrap the
                        // `List T` annotation
                        annot.as_ref().map(|a| {
                            Rc::new(Node::new(Expr::EmptyList(normalize(ctx, a)), sloc.clone()))
                        })
                    } else {
                        let elems: Vec<Rc<Node>> = fields
                            .into_iter()
                            .map(|(k, v)| {
                                Rc::new(Node::new(
                                    Expr::Record(vec![
                                        (Rc::from("mapKey"), Rc::new(Node::text(k, sloc.clone()))),
                                        (Rc::from("mapValue"), v),
                                    ]),
                                    sloc.clone(),
                                ))
                            })
                            .collect();
                        Some(Rc::new(Node::new(Expr::ListLiteral(elems), sloc.clone())))
                    }
                }
                None => None,
            };
            match reduced {
                Some(n) => n,
                None => Rc::new(Node::new(
                    Expr::ToMap {
                        record: r,
                        annot: annot.as_ref().map(|a| normalize(ctx, a)),
                    },
                    sloc,
                )),
            }
        }

        // merge on literal handlers and union/optional value
        Expr::Merge {
            handlers,
            union,
            annot,
        } => {
            let h = normalize(ctx, handlers);
            let u = normalize(ctx, union);
            match merge_values(ctx, &h, &u) {
                Some(v) => v,
                None => Rc::new(Node::new(
                    Expr::Merge {
                        handlers: h,
                        union: u,
                        annot: annot.as_ref().map(|a| normalize(ctx, a)),
                    },
                    sloc,
                )),
            }
        }

        // Interpolated text is a normal form: normalize each part, merge
        // adjacent text chunks, drop empty text chunks; a single text chunk
        // collapses to a plain text literal
        Expr::InterpolatedText(parts) => {
            let mut out: Vec<InterpolationPart> = Vec::new();
            for p in parts {
                match p {
                    InterpolationPart::Text(s) if s.is_empty() => {}
                    InterpolationPart::Text(s) => {
                        push_part(&mut out, InterpolationPart::Text(s.clone()))
                    }
                    InterpolationPart::Expr(e) => {
                        let n = normalize(ctx, e);
                        match &n.expr {
                            // a chunk that normalizes to a text literal merges
                            Expr::Text(s) => {
                                push_part(&mut out, InterpolationPart::Text(s.clone()))
                            }
                            // a chunk that is itself interpolated splices its parts
                            Expr::InterpolatedText(ps) => {
                                for q in ps {
                                    push_part(&mut out, q.clone());
                                }
                            }
                            other => push_part(
                                &mut out,
                                InterpolationPart::Expr(Rc::new(Node::new(
                                    other.clone(),
                                    sloc.clone(),
                                ))),
                            ),
                        }
                    }
                }
            }
            match out.len() {
                0 => Rc::new(Node::new(Expr::Text(Rc::from("")), sloc)),
                1 => match out.pop().unwrap() {
                    // `"${x}"` is just `x`
                    InterpolationPart::Expr(e) => e.clone(),
                    InterpolationPart::Text(s) => Rc::new(Node::new(Expr::Text(s), sloc)),
                },
                _ => Rc::new(Node::new(Expr::InterpolatedText(out), sloc)),
            }
        }

        // If with a literal condition
        Expr::If {
            condition,
            then_branch,
            else_branch,
        } => {
            let c = normalize(ctx, condition);
            // Lazy: only the taken branch normalizes. Stuck: both normalize,
            // unless a branch contains `fix` (must not unfold here)
            match &c.expr {
                Expr::Bool(true) => return normalize(ctx, then_branch),
                Expr::Bool(false) => return normalize(ctx, else_branch),
                _ => {}
            }
            let (t, e) = if contains_fix_app(ctx, then_branch) || contains_fix_app(ctx, else_branch)
            {
                (Rc::clone(then_branch), Rc::clone(else_branch))
            } else {
                (normalize(ctx, then_branch), normalize(ctx, else_branch))
            };
            match &c.expr {
                // `if x then y else y` -> y (same expression in both branches)
                _ if t.expr == e.expr => t,
                // `if x then True else False` -> x
                _ if matches!(t.expr, Expr::Bool(true)) && matches!(e.expr, Expr::Bool(false)) => c,
                _ => Rc::new(Node::new(
                    Expr::If {
                        condition: c,
                        then_branch: t,
                        else_branch: e,
                    },
                    sloc,
                )),
            }
        }

        // Annotations vanish
        Expr::Annot { expr, .. } => normalize(ctx, expr),

        // `[] : List T` keeps its (normalized) annotation (standard normal form)
        Expr::EmptyList(t) => Rc::new(Node::new(Expr::EmptyList(normalize(ctx, t)), sloc)),

        // `with` on a record literal: replace/add the field, recursing into
        // nested paths; `?` descends into an `Optional`; else stuck
        Expr::FieldModification {
            record,
            path,
            value,
        } => {
            use crate::ast::PathComponent;
            let r = normalize(ctx, record);
            let v = normalize(ctx, value);
            let stuck = || {
                Rc::new(Node::new(
                    Expr::FieldModification {
                        record: Rc::clone(&r),
                        path: path.clone(),
                        value: Rc::clone(&v),
                    },
                    sloc.clone(),
                ))
            };
            match (&r.expr, path.first()) {
                (Expr::Record(fields), Some(PathComponent::Label(_))) => {
                    let mut fields = fields.clone();
                    with_insert(ctx, &mut fields, path, v, &sloc);
                    Rc::new(Node::new(Expr::Record(fields), sloc))
                }
                (Expr::EmptyRecord, Some(PathComponent::Label(_))) => {
                    let mut fields = Vec::new();
                    with_insert(ctx, &mut fields, path, v, &sloc);
                    Rc::new(Node::new(Expr::Record(fields), sloc))
                }
                (Expr::OptionalSome(inner), Some(PathComponent::DescendOptional)) => {
                    if path.len() == 1 {
                        Rc::new(Node::new(Expr::OptionalSome(v), sloc))
                    } else {
                        let sub = Rc::new(Node::new(
                            Expr::FieldModification {
                                record: inner.clone(),
                                path: path[1..].to_vec(),
                                value: v,
                            },
                            sloc.clone(),
                        ));
                        Rc::new(Node::new(Expr::OptionalSome(normalize(ctx, &sub)), sloc))
                    }
                }
                (Expr::OptionalNone(ty), Some(PathComponent::DescendOptional)) => {
                    Rc::new(Node::new(Expr::OptionalNone(ty.clone()), sloc))
                }
                _ => stuck(),
            }
        }

        // Recursive record combine on literals (`{=} ∧ x` -> x, `x ∧ {=}` -> x;
        // guarded so ill-typed combines stay stuck and fail typecheck)
        Expr::Combine { left, right } => {
            let l = normalize(ctx, left);
            let r = normalize(ctx, right);
            let l_empty = record_fields(&l.expr).is_some_and(|f| f.is_empty());
            let r_empty = record_fields(&r.expr).is_some_and(|f| f.is_empty());
            if r_empty && could_be_record(&l) {
                return l;
            }
            if l_empty && could_be_record(&r) {
                return r;
            }
            // type-level combine on record types
            if matches!(&l.expr, Expr::RecordType(_)) || matches!(&r.expr, Expr::RecordType(_)) {
                if let Some(fields) =
                    combine_type_fields(ctx, &l, &r, |a, b| Expr::Combine { left: a, right: b })
                {
                    return normalize(ctx, &Rc::new(Node::new(Expr::RecordType(fields), sloc)));
                }
            }
            match combine_records(&l, &r) {
                // re-normalize so merged/sorted fields recurse properly
                Some(fields) => normalize(ctx, &Rc::new(Node::new(Expr::Record(fields), sloc))),
                None => Rc::new(Node::new(Expr::Combine { left: l, right: r }, sloc)),
            }
        }

        // Type-level recursive combine (`⩓`) on record types
        Expr::CombineTypes { left, right } => {
            let l = normalize(ctx, left);
            let r = normalize(ctx, right);
            match combine_type_fields(ctx, &l, &r, |a, b| Expr::CombineTypes { left: a, right: b })
            {
                Some(fields) => normalize(ctx, &Rc::new(Node::new(Expr::RecordType(fields), sloc))),
                None => Rc::new(Node::new(Expr::CombineTypes { left: l, right: r }, sloc)),
            }
        }

        // A bytes literal normalizes to a list of single-byte bytes literals
        Expr::Bytes(hex) => {
            let elems: Vec<Rc<Node>> = hex
                .as_ref()
                .as_bytes()
                .chunks(2)
                .map(|pair| {
                    Rc::new(Node::new(
                        Expr::Bytes(Rc::from(core::str::from_utf8(pair).unwrap())),
                        sloc.clone(),
                    ))
                })
                .collect();
            Rc::new(Node::new(Expr::ListLiteral(elems), sloc))
        }

        // Record literals: normalize fields, sort by key, merge duplicates
        Expr::Record(fields) => normalize_fields(ctx, node, fields, sloc, Expr::Record),
        Expr::RecordType(fields) => normalize_fields(ctx, node, fields, sloc, Expr::RecordType),
        // Union types: sort alternatives by name
        Expr::UnionType(variants) => {
            let mut changed = false;
            let mut out: Vec<(Rc<str>, Option<Rc<Node>>)> = Vec::with_capacity(variants.len());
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
            Rc::new(Node::new(Expr::UnionType(out), sloc))
        }

        // Right-biased (shallow) prefer on literals
        Expr::Prefer { left, right } => {
            let l = normalize(ctx, left);
            let r = normalize(ctx, right);
            // shallow right-biased merge on record types
            if matches!(&l.expr, Expr::RecordType(_)) || matches!(&r.expr, Expr::RecordType(_)) {
                let lf = match &l.expr {
                    Expr::RecordType(f) => Some(f.clone()),
                    _ => None,
                };
                let rf = match &r.expr {
                    Expr::RecordType(f) => Some(f.clone()),
                    _ => None,
                };
                if let (Some(lf), Some(rf)) = (lf, rf) {
                    if let Some(fields) =
                        merge_fields(lf, rf, &mut |_, rv| Some(Rc::new(rv.clone())))
                    {
                        let mut fields = fields;
                        fields.sort_by(|a, b| a.0.cmp(&b.0));
                        return Rc::new(Node::new(Expr::RecordType(fields), sloc));
                    }
                }
            }
            // `{=} ⫽ x` -> x and `x ⫽ {=}` -> x when the other side could
            // be a record (guarded so ill-typed terms stay stuck)
            let l_empty = record_fields(&l.expr).is_some_and(|f| f.is_empty());
            let r_empty = record_fields(&r.expr).is_some_and(|f| f.is_empty());
            if l_empty && could_be_record(&r) {
                return r;
            }
            if r_empty && could_be_record(&l) {
                return l;
            }
            match prefer_records(&l, &r) {
                Some(mut fields) => {
                    fields.sort_by(|a, b| a.0.cmp(&b.0));
                    Rc::new(Node::new(Expr::Record(fields), sloc))
                }
                // `l₀ ≡ r` rule: judgmentally equal operands collapse to the
                // left one (`x ⫽ x` -> `x`). Both sides are already normal, so
                // alpha-equivalence is the whole test.
                None if alpha_eq(&l, &r) => l,
                None => Rc::new(Node::new(Expr::Prefer { left: l, right: r }, sloc)),
            }
        }

        // Text concatenation: flatten the chain, normalize pieces, merge
        // adjacent literals (`"s" ++ "b" ++ x` -> `"sb" ++ x`; `"" ++ x` -> `x`)
        Expr::TextConcat(_, _) => {
            let mut pieces: Vec<Rc<Node>> = Vec::new();
            let mut stack: Vec<&Rc<Node>> = vec![node];
            while let Some(n) = stack.pop() {
                match &n.expr {
                    Expr::TextConcat(a, b) => {
                        stack.push(b);
                        stack.push(a);
                    }
                    _ => pieces.push(normalize(ctx, n)),
                }
            }
            let mut out: Vec<Rc<Node>> = Vec::with_capacity(pieces.len());
            for p in pieces {
                match (out.last().map(|n| &n.expr), &p.expr) {
                    (Some(Expr::Text(x)), Expr::Text(y)) => {
                        let merged = format!("{x}{y}");
                        *out.last_mut().unwrap() = Rc::new(Node::new(
                            Expr::Text(Rc::from(merged.as_str())),
                            sloc.clone(),
                        ));
                    }
                    (Some(Expr::Text(x)), _) if x.is_empty() => {
                        out.pop();
                        out.push(p);
                    }
                    (_, Expr::Text(y)) if y.is_empty() => {}
                    _ => out.push(p),
                }
            }
            // Mixed text/non-text pieces become an interpolated string
            // (`"hai" ++ x` ⇥ `"hai${x}"`); pure concatenation stays `++`
            let has_text = out
                .iter()
                .any(|n| matches!(&n.expr, Expr::Text(s) if !s.is_empty()));
            let has_expr = out.iter().any(|n| !matches!(&n.expr, Expr::Text(_)));
            if has_text && has_expr && out.len() > 1 {
                let parts: Vec<InterpolationPart> = out
                    .iter()
                    .filter_map(|n| match &n.expr {
                        Expr::Text(s) if s.is_empty() => None,
                        Expr::Text(s) => Some(InterpolationPart::Text(s.clone())),
                        _ => Some(InterpolationPart::Expr(n.clone())),
                    })
                    .collect();
                return Rc::new(Node::new(Expr::InterpolatedText(parts), sloc));
            }
            let mut acc = match out.first() {
                Some(n) => n.clone(),
                None => return Rc::new(Node::new(Expr::Text(Rc::from("")), sloc)),
            };
            for p in &out[1..] {
                acc = Rc::new(Node::new(Expr::TextConcat(acc, p.clone()), sloc.clone()));
            }
            acc
        }

        // List append (`[] : List T` counts as the empty list literal)
        Expr::ListAppend { list, element } => {
            let l = normalize(ctx, list);
            let r = normalize(ctx, element);
            let as_elems = |n: &Node| -> Option<Vec<Rc<Node>>> {
                match &n.expr {
                    Expr::ListLiteral(xs) => Some(xs.clone()),
                    Expr::EmptyList(_) => Some(Vec::new()),
                    _ => None,
                }
            };
            // `xs # ([] : List T)` -> xs and `([] : List T) # ys` -> ys
            if matches!(&r.expr, Expr::EmptyList(_)) {
                return l;
            }
            if matches!(&l.expr, Expr::EmptyList(_)) {
                return r;
            }
            match (as_elems(&l), as_elems(&r)) {
                (Some(mut xs), Some(ys)) => {
                    xs.extend(ys);
                    Rc::new(Node::new(Expr::ListLiteral(xs), sloc))
                }
                _ => Rc::new(Node::new(
                    Expr::ListAppend {
                        list: l,
                        element: r,
                    },
                    sloc,
                )),
            }
        }

        // Natural arithmetic (stays as-is unless both sides are naturals)
        Expr::Add(a, b) => {
            let a = normalize(ctx, a);
            let b = normalize(ctx, b);
            match (&a.expr, &b.expr) {
                (Expr::Natural(x), Expr::Natural(y)) => Rc::new(Node::new(
                    Expr::Natural(x.checked_add(*y).unwrap_or(u64::MAX)),
                    sloc,
                )),
                // `0 + x` / `x + 0` -> x
                (Expr::Natural(0), _) => b,
                (_, Expr::Natural(0)) => a,
                _ => Rc::new(Node::new(Expr::Add(a, b), sloc)),
            }
        }
        Expr::Subtract(a, b) => {
            let a = normalize(ctx, a);
            let b = normalize(ctx, b);
            match (&a.expr, &b.expr) {
                (Expr::Natural(x), Expr::Natural(y)) => {
                    Rc::new(Node::new(Expr::Natural(x.saturating_sub(*y)), sloc))
                }
                // `x - 0` -> x
                (_, Expr::Natural(0)) => a,
                _ => Rc::new(Node::new(Expr::Subtract(a, b), sloc)),
            }
        }
        Expr::Multiply(a, b) => {
            let a = normalize(ctx, a);
            let b = normalize(ctx, b);
            match (&a.expr, &b.expr) {
                (Expr::Natural(x), Expr::Natural(y)) => Rc::new(Node::new(
                    Expr::Natural(x.checked_mul(*y).unwrap_or(u64::MAX)),
                    sloc,
                )),
                // `0 * x` / `x * 0` -> 0, `1 * x` / `x * 1` -> x
                (Expr::Natural(0), _) | (_, Expr::Natural(0)) => {
                    Rc::new(Node::new(Expr::Natural(0), sloc))
                }
                (Expr::Natural(1), _) => b,
                (_, Expr::Natural(1)) => a,
                _ => Rc::new(Node::new(Expr::Multiply(a, b), sloc)),
            }
        }
        Expr::Divide(a, b) => nat_binop(
            ctx,
            a,
            b,
            sloc,
            |x, y| x.checked_div(y).unwrap_or(0),
            Expr::Divide,
        ),
        Expr::Modulo(a, b) => nat_binop(
            ctx,
            a,
            b,
            sloc,
            |x, y| x.checked_rem(y).unwrap_or(0),
            Expr::Modulo,
        ),

        // Booleans; symbolic rules only fire when the other side could be a
        // Bool (else `1 && True` would reduce and hide the type error)
        Expr::And(a, b) => {
            let a = normalize(ctx, a);
            let b = normalize(ctx, b);
            match (&a.expr, &b.expr) {
                (Expr::Bool(x), Expr::Bool(y)) => Rc::new(Node::new(Expr::Bool(*x && *y), sloc)),
                (Expr::Bool(false), _) | (_, Expr::Bool(false)) => {
                    Rc::new(Node::new(Expr::Bool(false), sloc))
                }
                (Expr::Bool(true), _) if could_be_bool(&b) => b,
                (_, Expr::Bool(true)) if could_be_bool(&a) => a,
                _ if a.expr == b.expr => a,
                _ => Rc::new(Node::new(Expr::And(a, b), sloc)),
            }
        }
        Expr::Or(a, b) => {
            let a = normalize(ctx, a);
            let b = normalize(ctx, b);
            match (&a.expr, &b.expr) {
                (Expr::Bool(x), Expr::Bool(y)) => Rc::new(Node::new(Expr::Bool(*x || *y), sloc)),
                (Expr::Bool(true), _) | (_, Expr::Bool(true)) => {
                    Rc::new(Node::new(Expr::Bool(true), sloc))
                }
                (Expr::Bool(false), _) if could_be_bool(&b) => b,
                (_, Expr::Bool(false)) if could_be_bool(&a) => a,
                _ if a.expr == b.expr => a,
                _ => Rc::new(Node::new(Expr::Or(a, b), sloc)),
            }
        }
        Expr::Not(a) => {
            let a = normalize(ctx, a);
            match &a.expr {
                Expr::Bool(x) => Rc::new(Node::new(Expr::Bool(!*x), sloc)),
                Expr::Not(inner) => inner.clone(),
                _ => Rc::new(Node::new(Expr::Not(a), sloc)),
            }
        }
        Expr::Equal(a, b) | Expr::NotEqual(a, b) => {
            let a = normalize(ctx, a);
            let b = normalize(ctx, b);
            let negate = matches!(&node.expr, Expr::NotEqual(..));
            let rebuild = |a: Rc<Node>, b: Rc<Node>, sloc: &SLoc| {
                Rc::new(Node::new(
                    if negate {
                        Expr::NotEqual(a, b)
                    } else {
                        Expr::Equal(a, b)
                    },
                    sloc.clone(),
                ))
            };
            // Equality reduces on identical literals of the basic scalar types
            let lit_eq = match (&a.expr, &b.expr) {
                (Expr::Bool(x), Expr::Bool(y)) => Some(x == y),
                (Expr::Natural(x), Expr::Natural(y)) => Some(x == y),
                (Expr::Integer(x), Expr::Integer(y)) => Some(x == y),
                (Expr::Text(x), Expr::Text(y)) => Some(x == y),
                _ => None,
            };
            if let Some(r) = lit_eq {
                return Rc::new(Node::new(Expr::Bool(if negate { !r } else { r }), sloc));
            }
            // Symbolic rules: `x == x` -> True (`x != x` -> False), and
            // comparison against a Bool literal projects the other side
            if a.expr == b.expr {
                return Rc::new(Node::new(Expr::Bool(!negate), sloc));
            }
            match (&a.expr, &b.expr) {
                (Expr::Bool(true), _) if could_be_bool(&b) => {
                    return if negate {
                        Rc::new(Node::new(Expr::Not(b), sloc))
                    } else {
                        b
                    };
                }
                (_, Expr::Bool(true)) if could_be_bool(&a) => {
                    return if negate {
                        Rc::new(Node::new(Expr::Not(a), sloc))
                    } else {
                        a
                    };
                }
                (Expr::Bool(false), _) if could_be_bool(&b) => {
                    return if negate {
                        b
                    } else {
                        Rc::new(Node::new(Expr::Not(b), sloc))
                    };
                }
                (_, Expr::Bool(false)) if could_be_bool(&a) => {
                    return if negate {
                        a
                    } else {
                        Rc::new(Node::new(Expr::Not(a), sloc))
                    };
                }
                _ => {}
            }
            rebuild(a, b, &sloc)
        }

        // Binders: normalize annotations; a body containing `fix` stays
        // unnormalized (unfolding under the binder would diverge)
        Expr::Lambda { binder, body } => {
            let b = map_binder(binder, binder.value.clone(), |t| normalize(ctx, t));
            let nb = if contains_fix_app(ctx, body) {
                Rc::clone(body)
            } else {
                normalize(ctx, body)
            };
            if Rc::ptr_eq(&b, binder) && Rc::ptr_eq(&nb, body) {
                return Rc::clone(node);
            }
            Rc::new(Node::new(
                Expr::Lambda {
                    binder: b,
                    body: nb,
                },
                sloc,
            ))
        }
        Expr::Forall { binder, body } => {
            let b = map_binder(binder, binder.value.clone(), |t| normalize(ctx, t));
            let nb = if contains_fix_app(ctx, body) {
                Rc::clone(body)
            } else {
                normalize(ctx, body)
            };
            if Rc::ptr_eq(&b, binder) && Rc::ptr_eq(&nb, body) {
                return Rc::clone(node);
            }
            Rc::new(Node::new(
                Expr::Forall {
                    binder: b,
                    body: nb,
                },
                sloc,
            ))
        }

        // Everything else: normalize children, stay stuck. If no child moved,
        // hand back the input allocation instead of rebuilding the node.
        other => match map_children(other, &mut |c| normalize(ctx, c)) {
            Some(e) => Rc::new(Node::new(e, sloc)),
            None => Rc::clone(node),
        },
    }
}

/// Could this normalized node still be a Bool? (Guards the symbolic boolean
/// rules so ill-typed terms like `1 && True` stay stuck and fail typecheck.)
fn could_be_bool(n: &Node) -> bool {
    !matches!(
        &n.expr,
        Expr::Natural(_) | Expr::Integer(_) | Expr::Double(_) | Expr::Text(_)
    )
}

/// Could this normalized node still be a record?
fn could_be_record(n: &Node) -> bool {
    !matches!(
        &n.expr,
        Expr::Natural(_) | Expr::Integer(_) | Expr::Double(_) | Expr::Text(_) | Expr::Bool(_)
    )
}

/// Normalize a binary natural operator: reduces when both sides normalize
/// to natural literals, otherwise stays stuck with normalized operands.
fn nat_binop(
    ctx: &Context,
    a: &Rc<Node>,
    b: &Rc<Node>,
    sloc: SLoc,
    op: fn(u64, u64) -> u64,
    rebuild: fn(Rc<Node>, Rc<Node>) -> Expr,
) -> Rc<Node> {
    let a = normalize(ctx, a);
    let b = normalize(ctx, b);
    match (&a.expr, &b.expr) {
        (Expr::Natural(x), Expr::Natural(y)) => Rc::new(Node::new(Expr::Natural(op(*x, *y)), sloc)),
        _ => Rc::new(Node::new(rebuild(a, b), sloc)),
    }
}

// Record operations

/// Fields of a record literal (accepting both `Record` and `EmptyRecord`)
fn record_fields(expr: &Expr) -> Option<Vec<(Rc<str>, Rc<Node>)>> {
    match expr {
        Expr::Record(fields) => Some(fields.clone()),
        Expr::EmptyRecord => Some(Vec::new()),
        _ => None,
    }
}

/// Split a date-time literal's raw text into its record form:
/// `{ date, time }` plus `timeZone` when a `±HH:MM` suffix is present.
/// Returns None when the literal is malformed.
fn datetime_record(raw: &str, sloc: &SLoc) -> Option<Vec<(Rc<str>, Rc<Node>)>> {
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
    let date = Rc::from(&raw[..10]);
    let time = Rc::from(&raw[11..time_end]);
    let mut fields: Vec<(Rc<str>, Rc<Node>)> = vec![
        (
            Rc::from("date"),
            Rc::new(Node::new(Expr::DateLit(date), sloc.clone())),
        ),
        (
            Rc::from("time"),
            Rc::new(Node::new(Expr::TimeLit(time), sloc.clone())),
        ),
    ];
    if has_tz {
        let tz = Rc::from(&raw[time_end..]);
        fields.push((
            Rc::from("timeZone"),
            Rc::new(Node::new(Expr::TimeZoneLit(tz), sloc.clone())),
        ));
    }
    Some(fields)
}

/// Merge `right` into `left`; `overlap` combines shared keys (`None` =
/// stuck). Shared by record and record-type combine/prefer.
pub(crate) fn merge_fields(
    mut left: Vec<(Rc<str>, Rc<Node>)>,
    right: Vec<(Rc<str>, Rc<Node>)>,
    overlap: &mut dyn FnMut(&Node, &Node) -> Option<Rc<Node>>,
) -> Option<Vec<(Rc<str>, Rc<Node>)>> {
    for (name, r_value) in right {
        if let Some(entry) = left.iter_mut().find(|(k, _)| *k == name) {
            entry.1 = overlap(entry.1.as_ref(), &r_value)?;
        } else {
            left.push((name, r_value));
        }
    }
    Some(left)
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
    node: &Rc<Node>,
    fields: &[(Rc<str>, Rc<Node>)],
    sloc: SLoc,
    wrap: fn(Vec<(Rc<str>, Rc<Node>)>) -> Expr,
) -> Rc<Node> {
    let mut changed = false;
    let mut out: Vec<(Rc<str>, Rc<Node>)> = Vec::with_capacity(fields.len());
    for (k, v) in fields {
        let nv = normalize(ctx, v);
        changed |= !Rc::ptr_eq(&nv, v);
        out.push((k.clone(), nv));
    }
    if !changed && strictly_sorted(&out) {
        return Rc::clone(node);
    }
    Rc::new(Node::new(wrap(normalize_sorted_fields(ctx, out)), sloc))
}

/// Normalize a record's field list: sort by key and merge duplicate keys
/// with a recursive combine (standard normal form).
fn normalize_sorted_fields(
    ctx: &Context,
    mut fields: Vec<(Rc<str>, Rc<Node>)>,
) -> Vec<(Rc<str>, Rc<Node>)> {
    fields.sort_by(|a, b| a.0.cmp(&b.0));
    // Fold sorted entries in; a non-record duplicate keeps a stuck `a ∧ b`
    let mut out: Vec<(Rc<str>, Rc<Node>)> = Vec::with_capacity(fields.len());
    for (k, v) in fields {
        out = merge_fields(core::mem::take(&mut out), vec![(k, v)], &mut |l, r| {
            Some(match combine_records(l, r) {
                Some(m) => Rc::new(Node::new(Expr::Record(m), r.sloc.clone())),
                None => normalize(
                    ctx,
                    &Rc::new(Node::new(
                        Expr::Combine {
                            left: Rc::new(l.clone()),
                            right: Rc::new(r.clone()),
                        },
                        r.sloc.clone(),
                    )),
                ),
            })
        })
        .unwrap_or_default();
    }
    out
}

/// Push an interpolation part, merging it into a preceding text part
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
    l: &Rc<Node>,
    r: &Rc<Node>,
    op: fn(Rc<Node>, Rc<Node>) -> Expr,
) -> Option<Vec<(Rc<str>, Rc<Node>)>> {
    let lf = match &l.expr {
        Expr::RecordType(f) => f.clone(),
        _ => return None,
    };
    let rf = match &r.expr {
        Expr::RecordType(f) => f.clone(),
        _ => return None,
    };
    if lf.is_empty() {
        return Some(rf);
    }
    if rf.is_empty() {
        return Some(lf);
    }
    merge_fields(lf, rf, &mut |lv, rv| {
        Some(normalize(
            ctx,
            &Rc::new(Node::new(
                op(Rc::new(lv.clone()), Rc::new(rv.clone())),
                lv.sloc.clone(),
            )),
        ))
    })
}

/// Recursive combine of two record literals: shared fields must both be
/// records; empty record is the identity.
fn combine_records(l: &Node, r: &Node) -> Option<Vec<(Rc<str>, Rc<Node>)>> {
    if record_fields(&l.expr).is_some_and(|f| f.is_empty()) {
        return record_fields(&r.expr);
    }
    if record_fields(&r.expr).is_some_and(|f| f.is_empty()) {
        return record_fields(&l.expr);
    }
    let l_fields = record_fields(&l.expr)?;
    let r_fields = record_fields(&r.expr)?;
    merge_fields(l_fields, r_fields, &mut |lv, rv| {
        // Overlapping: both must be records, merged recursively
        combine_records(lv, rv).map(|m| Rc::new(Node::new(Expr::Record(m), rv.sloc.clone())))
    })
}

/// `merge handlers union` on values: pick the handler for the union
/// alternative and either return it directly (bare alternative / `None`) or
/// apply it to the payload. `Optional` values behave as the union
/// `< None | Some : a >`. Returns `None` when the merge stays stuck.
fn merge_values(ctx: &Context, handlers: &Rc<Node>, union: &Rc<Node>) -> Option<Rc<Node>> {
    let hfields = record_fields(&handlers.expr)?;
    let (name, payload): (Rc<str>, Option<&Rc<Node>>) = match &union.expr {
        Expr::UnionLiteral {
            constructor, value, ..
        } => (constructor.clone(), value.as_ref()),
        Expr::OptionalSome(v) => (Rc::from("Some"), Some(v)),
        Expr::OptionalNone(_) => (Rc::from("None"), None),
        _ => return None,
    };
    let (_, handler) = hfields.iter().find(|(k, _)| *k == name)?;
    match payload {
        Some(v) => match &handler.expr {
            Expr::Lambda { binder, body } => {
                Some(normalize(ctx, &Rc::new(subst(body, &binder.name, v))))
            }
            // Non-lambda handler: apply it syntactically (may stay stuck)
            _ => Some(normalize(
                ctx,
                &Rc::new(Node::app(
                    (**handler).clone(),
                    (**v).clone(),
                    v.sloc.clone(),
                )),
            )),
        },
        None => Some(Rc::clone(handler)),
    }
}

/// Right-biased shallow merge of two record literals (`//`)
fn prefer_records(l: &Node, r: &Node) -> Option<Vec<(Rc<str>, Rc<Node>)>> {
    merge_fields(
        record_fields(&l.expr)?,
        record_fields(&r.expr)?,
        &mut |_, rv| Some(Rc::new(rv.clone())),
    )
}

/// Apply `record with path = value` to a record literal's field list
/// (standard `with` rules): a single-component path replaces or adds the
/// field; a longer path recurses into the existing field value, or creates
/// intermediate records when the field is absent.
fn with_insert(
    ctx: &Context,
    fields: &mut Vec<(Rc<str>, Rc<Node>)>,
    path: &[crate::ast::PathComponent],
    value: Rc<Node>,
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
            let inner = Rc::new(Node::new(
                Expr::FieldModification {
                    record: entry.1.clone(),
                    path: rest.to_vec(),
                    value,
                },
                sloc.clone(),
            ));
            entry.1 = normalize(ctx, &inner);
        }
        None => {
            let inner = if rest.is_empty() {
                value
            } else {
                let mut sub: Vec<(Rc<str>, Rc<Node>)> = Vec::new();
                with_insert(ctx, &mut sub, rest, value, sloc);
                Rc::new(Node::new(Expr::Record(sub), sloc.clone()))
            };
            fields.push((label, inner));
        }
    }
}

// Helpers

impl Var {
    fn into_expr(self) -> Expr {
        Expr::Var(self)
    }
}

/// Rebuild a binder with a mapped declared type and a new bound value,
/// sharing the binder itself when both come back unchanged.
fn map_binder<F: FnMut(&Rc<Node>) -> Rc<Node>>(
    binder: &Rc<VarDef>,
    value: Option<Rc<Node>>,
    mut f: F,
) -> Rc<VarDef> {
    let declared = binder.declared_type.as_ref().map(|t| f(t));
    let same = |new: &Option<Rc<Node>>, old: &Option<Rc<Node>>| match (new, old) {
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
pub(crate) fn rebuild_binder<F: Fn(&Rc<Node>) -> Rc<Node>>(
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
fn rebuild_let_binder<F: Fn(&Rc<Node>) -> Rc<Node>>(
    binder: &Rc<VarDef>,
    value: Rc<Node>,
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
fn remap_binder<F: Fn(&Rc<Node>) -> Rc<Node>>(
    binder: &Rc<VarDef>,
    name: Rc<str>,
    sloc: SLoc,
    value: Option<Rc<Node>>,
    f: F,
) -> Rc<VarDef> {
    Rc::new(VarDef {
        name,
        sloc,
        declared_type: binder.declared_type.as_ref().map(|t| f(t)),
        value,
        ty: core::cell::RefCell::new(None),
    })
}

/// Map every direct child of an expression with `f`.
/// Map every direct child of an expression with `f`.
///
/// Returns `None` when every mapped child came back as the same allocation, so
/// the caller can hand back the node it already has instead of rebuilding it.
/// That is what makes normalizing an already-normal tree allocation-free.
pub(crate) fn map_children<F: FnMut(&Rc<Node>) -> Rc<Node>>(
    expr: &Expr,
    f: &mut F,
) -> Option<Expr> {
    let mut changed = false;
    let out = {
        let mut n = |c: &Rc<Node>| {
            let out = f(c);
            changed |= !Rc::ptr_eq(&out, c);
            out
        };
        match expr {
            Expr::Natural(_)
            | Expr::Integer(_)
            | Expr::Double(_)
            | Expr::Bool(_)
            | Expr::Text(_)
            | Expr::Bytes(_)
            | Expr::TimeLit(_)
            | Expr::DateLit(_)
            | Expr::TimeZoneLit(_)
            | Expr::DateTimeLit(_)
            | Expr::BytesType
            | Expr::TimeType
            | Expr::DateType
            | Expr::TimeZoneType
            | Expr::Var(_)
            | Expr::Builtin(_)
            | Expr::NaturalType
            | Expr::IntegerType
            | Expr::DoubleType
            | Expr::BoolType
            | Expr::TextType
            | Expr::TypeType
            | Expr::KindType
            | Expr::SortType
            | Expr::EmptyRecord
            | Expr::Import(_) => expr.clone(),
            // Map values are terms too: rebuild the tree with mapped values
            Expr::Map(m) => {
                let mut out = crate::map::PMap::new();
                for (k, v) in m.iter() {
                    out = out.insert(k, n(&v));
                }
                Expr::Map(Rc::new(out))
            }
            Expr::App { func, arg } => Expr::App {
                func: n(func),
                arg: n(arg),
            },
            Expr::If {
                condition,
                then_branch,
                else_branch,
            } => Expr::If {
                condition: n(condition),
                then_branch: n(then_branch),
                else_branch: n(else_branch),
            },
            Expr::Annot {
                expr,
                type_annotation,
            } => Expr::Annot {
                expr: n(expr),
                type_annotation: n(type_annotation),
            },
            Expr::Assert {
                expr,
                type_annotation,
            } => Expr::Assert {
                expr: n(expr),
                type_annotation: n(type_annotation),
            },
            Expr::AssertEquiv { left, right } => Expr::AssertEquiv {
                left: n(left),
                right: n(right),
            },
            Expr::Combine { left, right } => Expr::Combine {
                left: n(left),
                right: n(right),
            },
            Expr::Merge {
                handlers,
                union,
                annot,
            } => Expr::Merge {
                handlers: n(handlers),
                union: n(union),
                annot: annot.as_ref().map(|a| n(a)),
            },
            Expr::ToMap { record, annot } => Expr::ToMap {
                record: n(record),
                annot: annot.as_ref().map(|a| n(a)),
            },
            Expr::Record(fields) => {
                Expr::Record(fields.iter().map(|(k, v)| (k.clone(), n(v))).collect())
            }
            Expr::RecordType(fields) => {
                Expr::RecordType(fields.iter().map(|(k, v)| (k.clone(), n(v))).collect())
            }
            Expr::FieldAccess { record, field } => Expr::FieldAccess {
                record: n(record),
                field: field.clone(),
            },
            Expr::ProjectByLabels { record, fields } => Expr::ProjectByLabels {
                record: n(record),
                fields: fields.clone(),
            },
            Expr::ProjectByType { record, selector } => Expr::ProjectByType {
                record: n(record),
                selector: n(selector),
            },
            Expr::FieldModification {
                record,
                path,
                value,
            } => Expr::FieldModification {
                record: n(record),
                path: path.clone(),
                value: n(value),
            },
            Expr::ListLiteral(elements) => {
                Expr::ListLiteral(elements.iter().map(|e| n(e)).collect())
            }
            Expr::EmptyList(t) => Expr::EmptyList(n(t)),
            Expr::ListType(t) => Expr::ListType(n(t)),
            Expr::ListAppend { list, element } => Expr::ListAppend {
                list: n(list),
                element: n(element),
            },
            Expr::OptionalSome(v) => Expr::OptionalSome(n(v)),
            Expr::OptionalNone(t) => Expr::OptionalNone(n(t)),
            Expr::OptionalType(t) => Expr::OptionalType(n(t)),
            Expr::UnionLiteral {
                constructor,
                value,
                union_type,
            } => Expr::UnionLiteral {
                constructor: constructor.clone(),
                value: value.as_ref().map(|v| n(v)),
                union_type: n(union_type),
            },
            Expr::UnionType(variants) => Expr::UnionType(
                variants
                    .iter()
                    .map(|(k, v)| (k.clone(), v.as_ref().map(|v| n(v))))
                    .collect(),
            ),
            Expr::CombineTypes { left, right } => Expr::CombineTypes {
                left: n(left),
                right: n(right),
            },
            Expr::TypeEquiv { left, right } => Expr::TypeEquiv {
                left: n(left),
                right: n(right),
            },
            Expr::Prefer { left, right } => Expr::Prefer {
                left: n(left),
                right: n(right),
            },
            Expr::TypeApp { tycon, arg } => Expr::TypeApp {
                tycon: n(tycon),
                arg: n(arg),
            },
            Expr::ImportAlt { left, right } => Expr::ImportAlt {
                left: n(left),
                right: n(right),
            },
            Expr::And(a, b) => Expr::And(n(a), n(b)),
            Expr::Or(a, b) => Expr::Or(n(a), n(b)),
            Expr::Not(a) => Expr::Not(n(a)),
            Expr::Equal(a, b) => Expr::Equal(n(a), n(b)),
            Expr::NotEqual(a, b) => Expr::NotEqual(n(a), n(b)),
            Expr::Less(a, b) => Expr::Less(n(a), n(b)),
            Expr::LessOrEqual(a, b) => Expr::LessOrEqual(n(a), n(b)),
            Expr::Greater(a, b) => Expr::Greater(n(a), n(b)),
            Expr::GreaterOrEqual(a, b) => Expr::GreaterOrEqual(n(a), n(b)),
            Expr::Add(a, b) => Expr::Add(n(a), n(b)),
            Expr::Subtract(a, b) => Expr::Subtract(n(a), n(b)),
            Expr::Multiply(a, b) => Expr::Multiply(n(a), n(b)),
            Expr::Divide(a, b) => Expr::Divide(n(a), n(b)),
            Expr::Modulo(a, b) => Expr::Modulo(n(a), n(b)),
            Expr::TextConcat(a, b) => Expr::TextConcat(n(a), n(b)),
            Expr::InterpolatedText(parts) => Expr::InterpolatedText(
                parts
                    .iter()
                    .map(|p| match p {
                        InterpolationPart::Text(t) => InterpolationPart::Text(t.clone()),
                        InterpolationPart::Expr(e) => InterpolationPart::Expr(n(e)),
                    })
                    .collect(),
            ),
            // Binders are handled by callers that rebuild binders
            Expr::Lambda { .. } | Expr::Forall { .. } | Expr::Let { .. } => {
                unreachable!("binder expressions must be rebuilt by their callers")
            }
        }
    };
    if changed {
        Some(out)
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ast::Parser;

    fn parse(s: &str) -> Rc<Node> {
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
            "\\f : Natural -> forall _ : Natural -> \\x : Natural -> f x"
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
        assert!(matches!(&n.expr, Expr::ListType(_)));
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
        assert!(matches!(&n.expr, Expr::Var(_)));
    }
}
