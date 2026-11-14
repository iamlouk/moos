//! Persistent map for the core `Map k v` extension type: a ref-counted AVL
//! tree with path copying, so inserts/merges share unchanged subtrees instead
//! of deep-copying. Keys are `Text` or `Natural` (anything else is rejected
//! by the builtins). Iteration is in sorted key order.

use alloc::rc::Rc;
use alloc::vec::Vec;
use core::cmp::Ordering;

use crate::ast::Node;

/// A map key: `Text` or `Natural` only (enforced by the `Map/*` builtins)
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum MapKey {
    Text(Rc<str>),
    Natural(u64),
}

#[derive(Debug)]
struct TreeNode {
    key: MapKey,
    value: Rc<Node>,
    left: Option<Rc<TreeNode>>,
    right: Option<Rc<TreeNode>>,
    height: u8,
}

/// A persistent, immutable map. Cheap to clone (Rc root).
#[derive(Clone, Debug, Default)]
pub struct PMap {
    root: Option<Rc<TreeNode>>,
    len: usize,
}

fn height(n: &Option<Rc<TreeNode>>) -> u8 {
    n.as_ref().map_or(0, |t| t.height)
}

fn mk(
    key: MapKey,
    value: Rc<Node>,
    left: Option<Rc<TreeNode>>,
    right: Option<Rc<TreeNode>>,
) -> Rc<TreeNode> {
    let h = 1 + height(&left).max(height(&right));
    Rc::new(TreeNode {
        key,
        value,
        left,
        right,
        height: h,
    })
}

fn balance_factor(n: &TreeNode) -> i8 {
    height(&n.left) as i8 - height(&n.right) as i8
}

fn rotate_right(n: &Rc<TreeNode>) -> Rc<TreeNode> {
    let l = n.left.as_ref().unwrap();
    mk(
        l.key.clone(),
        l.value.clone(),
        l.left.clone(),
        Some(mk(
            n.key.clone(),
            n.value.clone(),
            l.right.clone(),
            n.right.clone(),
        )),
    )
}

fn rotate_left(n: &Rc<TreeNode>) -> Rc<TreeNode> {
    let r = n.right.as_ref().unwrap();
    mk(
        r.key.clone(),
        r.value.clone(),
        Some(mk(
            n.key.clone(),
            n.value.clone(),
            n.left.clone(),
            r.left.clone(),
        )),
        r.right.clone(),
    )
}

fn rebalance(n: Rc<TreeNode>) -> Rc<TreeNode> {
    let bf = balance_factor(&n);
    if bf > 1 {
        let l = n.left.as_ref().unwrap();
        if balance_factor(l) < 0 {
            let n = mk(
                n.key.clone(),
                n.value.clone(),
                Some(rotate_left(l)),
                n.right.clone(),
            );
            rotate_right(&n)
        } else {
            rotate_right(&n)
        }
    } else if bf < -1 {
        let r = n.right.as_ref().unwrap();
        if balance_factor(r) > 0 {
            let n = mk(
                n.key.clone(),
                n.value.clone(),
                n.left.clone(),
                Some(rotate_right(r)),
            );
            rotate_left(&n)
        } else {
            rotate_left(&n)
        }
    } else {
        n
    }
}

fn insert_into(
    n: &Option<Rc<TreeNode>>,
    key: MapKey,
    value: Rc<Node>,
) -> (Option<Rc<TreeNode>>, bool) {
    match n {
        None => (Some(mk(key, value, None, None)), true),
        Some(t) => match key.cmp(&t.key) {
            Ordering::Less => {
                let (l, ins) = insert_into(&t.left, key, value);
                (
                    Some(rebalance(mk(
                        t.key.clone(),
                        t.value.clone(),
                        l,
                        t.right.clone(),
                    ))),
                    ins,
                )
            }
            Ordering::Greater => {
                let (r, ins) = insert_into(&t.right, key, value);
                (
                    Some(rebalance(mk(
                        t.key.clone(),
                        t.value.clone(),
                        t.left.clone(),
                        r,
                    ))),
                    ins,
                )
            }
            Ordering::Equal => (Some(mk(key, value, t.left.clone(), t.right.clone())), false),
        },
    }
}

fn remove_min(n: &Rc<TreeNode>) -> (Option<Rc<TreeNode>>, Rc<TreeNode>) {
    match &n.left {
        None => (n.right.clone(), n.clone()),
        Some(l) => {
            let (rest, min) = remove_min(l);
            (
                Some(rebalance(mk(
                    n.key.clone(),
                    n.value.clone(),
                    rest,
                    n.right.clone(),
                ))),
                min,
            )
        }
    }
}

fn delete_from(n: &Option<Rc<TreeNode>>, key: &MapKey) -> (Option<Rc<TreeNode>>, bool) {
    match n {
        None => (None, false),
        Some(t) => match key.cmp(&t.key) {
            Ordering::Less => {
                let (l, del) = delete_from(&t.left, key);
                (
                    Some(rebalance(mk(
                        t.key.clone(),
                        t.value.clone(),
                        l,
                        t.right.clone(),
                    ))),
                    del,
                )
            }
            Ordering::Greater => {
                let (r, del) = delete_from(&t.right, key);
                (
                    Some(rebalance(mk(
                        t.key.clone(),
                        t.value.clone(),
                        t.left.clone(),
                        r,
                    ))),
                    del,
                )
            }
            Ordering::Equal => {
                let (rest, _) = match (&t.left, &t.right) {
                    (None, _) => (t.right.clone(), t.clone()),
                    (_, Some(_)) => {
                        let (r, min) = remove_min(&t.right.as_ref().unwrap());
                        (
                            Some(mk(min.key.clone(), min.value.clone(), t.left.clone(), r)),
                            min,
                        )
                    }
                    (Some(_), None) => (t.left.clone(), t.clone()),
                };
                (rest, true)
            }
        },
    }
}

fn lookup_in<'a>(n: &'a Option<Rc<TreeNode>>, key: &MapKey) -> Option<&'a Rc<Node>> {
    match n {
        None => None,
        Some(t) => match key.cmp(&t.key) {
            Ordering::Less => lookup_in(&t.left, key),
            Ordering::Greater => lookup_in(&t.right, key),
            Ordering::Equal => Some(&t.value),
        },
    }
}

fn collect_in(n: &Option<Rc<TreeNode>>, out: &mut Vec<(MapKey, Rc<Node>)>) {
    if let Some(t) = n {
        collect_in(&t.left, out);
        out.push((t.key.clone(), t.value.clone()));
        collect_in(&t.right, out);
    }
}

fn collect_in_ref<'a>(n: &'a Option<Rc<TreeNode>>, out: &mut Vec<(MapKey, &'a Rc<Node>)>) {
    if let Some(t) = n {
        collect_in_ref(&t.left, out);
        out.push((t.key.clone(), &t.value));
        collect_in_ref(&t.right, out);
    }
}

impl PMap {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn len(&self) -> usize {
        self.len
    }

    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    pub fn lookup(&self, key: &MapKey) -> Option<&Rc<Node>> {
        lookup_in(&self.root, key)
    }

    /// Insert or replace; returns the new map (shares subtrees with `self`)
    pub fn insert(&self, key: MapKey, value: Rc<Node>) -> Self {
        let (root, ins) = insert_into(&self.root, key, value);
        Self {
            root,
            len: self.len + if ins { 1 } else { 0 },
        }
    }

    pub fn delete(&self, key: &MapKey) -> Self {
        let (root, del) = delete_from(&self.root, key);
        Self {
            root,
            len: self.len - if del { 1 } else { 0 },
        }
    }

    /// Right-biased merge: entries of `other` win on key clashes
    pub fn merge(&self, other: &Self) -> Self {
        let mut out = self.clone();
        for (k, v) in other.iter() {
            out = out.insert(k.clone(), v.clone());
        }
        out
    }

    /// Sorted (key order) entries
    pub fn iter(&self) -> Vec<(MapKey, Rc<Node>)> {
        let mut out = Vec::with_capacity(self.len);
        collect_in(&self.root, &mut out);
        out
    }

    /// Sorted (key order) entries, borrowing the values
    pub fn iter_refs(&self) -> Vec<(MapKey, &Rc<Node>)> {
        let mut out = Vec::with_capacity(self.len);
        collect_in_ref(&self.root, &mut out);
        out
    }

    /// Structural equality of keys plus a value-equality predicate
    pub fn eq_with(&self, other: &Self, veq: &dyn Fn(&Node, &Node) -> bool) -> bool {
        if self.len != other.len {
            return false;
        }
        self.iter()
            .into_iter()
            .zip(other.iter())
            .all(|((k1, v1), (k2, v2))| k1 == k2 && veq(&v1, &v2))
    }
}

/// `Node` has no `PartialEq` (equality goes through `alpha_eq`), so map
/// equality compares values by printed form — same interning idea as
/// `TypePool`
impl PartialEq for PMap {
    fn eq(&self, other: &Self) -> bool {
        self.eq_with(other, &|a, b| {
            alloc::format!("{}", a) == alloc::format!("{}", b)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ast::Node;

    fn t(s: &str) -> Rc<Node> {
        Rc::new(Node::text(Rc::from(s), crate::SLoc::unknown()))
    }

    fn txt(n: &Rc<Node>) -> String {
        alloc::format!("{}", n)
    }

    fn keys(m: &PMap) -> Vec<MapKey> {
        m.iter().into_iter().map(|(k, _)| k).collect()
    }

    #[test]
    fn insert_lookup_delete() {
        let m = PMap::new().insert(MapKey::Text(Rc::from("b")), t("2"));
        let m = m.insert(MapKey::Text(Rc::from("a")), t("1"));
        let m = m.insert(MapKey::Natural(7), t("7"));
        assert_eq!(m.len(), 3);
        assert_eq!(
            txt(m.lookup(&MapKey::Text(Rc::from("a"))).unwrap()),
            txt(&t("1"))
        );
        assert_eq!(txt(m.lookup(&MapKey::Natural(7)).unwrap()), txt(&t("7")));
        assert!(m.lookup(&MapKey::Text(Rc::from("z"))).is_none());
        let m = m.insert(MapKey::Text(Rc::from("a")), t("9"));
        assert_eq!(m.len(), 3);
        assert_eq!(
            txt(m.lookup(&MapKey::Text(Rc::from("a"))).unwrap()),
            txt(&t("9"))
        );
        let m = m.delete(&MapKey::Natural(7));
        assert_eq!(m.len(), 2);
        assert!(m.lookup(&MapKey::Natural(7)).is_none());
    }

    #[test]
    fn sorted_iter_and_merge() {
        let a = PMap::new()
            .insert(MapKey::Text(Rc::from("b")), t("1"))
            .insert(MapKey::Natural(3), t("2"))
            .insert(MapKey::Text(Rc::from("a")), t("3"));
        let b = PMap::new()
            .insert(MapKey::Text(Rc::from("b")), t("override"))
            .insert(MapKey::Text(Rc::from("c")), t("4"));
        assert_eq!(
            keys(&a),
            vec![
                MapKey::Text(Rc::from("a")),
                MapKey::Text(Rc::from("b")),
                MapKey::Natural(3)
            ]
        );
        let m = a.merge(&b);
        assert_eq!(m.len(), 4);
        assert_eq!(
            txt(m.lookup(&MapKey::Text(Rc::from("b"))).unwrap()),
            txt(&t("override"))
        );
    }

    #[test]
    fn sharing_and_stress() {
        let mut m = PMap::new();
        for i in 0..1000u64 {
            m = m.insert(MapKey::Natural(i), t("v"));
        }
        assert_eq!(m.len(), 1000);
        for i in 0..1000u64 {
            assert!(m.lookup(&MapKey::Natural(i)).is_some());
        }
        let m2 = m.delete(&MapKey::Natural(500));
        assert_eq!(m2.len(), 999);
        assert!(m.lookup(&MapKey::Natural(500)).is_some());
        assert!(m2.lookup(&MapKey::Natural(500)).is_none());
        let ks = keys(&m2);
        let mut sorted = ks.clone();
        sorted.sort();
        assert_eq!(ks, sorted);
    }
}
