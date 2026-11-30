//! Persistent map for the core `Map k v` extension type: a ref-counted AVL
//! tree with path copying, so inserts/merges share unchanged subtrees instead
//! of deep-copying. Keys are `Text` or `Natural` (anything else is rejected
//! by the builtins). Iteration is in sorted key order.

use alloc::rc::Rc;
use alloc::vec::Vec;
use core::cmp::Ordering;

use crate::ast::Expr;

/// A map key: `Text` or `Natural` only (enforced by the `Map/*` builtins)
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum MapKey {
    Text(Rc<str>),
    Natural(u64),
}

#[derive(Debug)]
struct TreeNode {
    key: MapKey,
    value: Rc<Expr>,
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
    value: Rc<Expr>,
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
    value: Rc<Expr>,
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
                let rest = match (&t.left, &t.right) {
                    (None, _) => t.right.clone(),
                    (_, Some(_)) => {
                        let (r, min) = remove_min(t.right.as_ref().unwrap());
                        // The spliced node inherits `t`'s children, so
                        // `remove_min` shortening the right subtree can leave
                        // it unbalanced: it needs the same rebalance the
                        // recursive arms do.
                        Some(rebalance(mk(
                            min.key.clone(),
                            min.value.clone(),
                            t.left.clone(),
                            r,
                        )))
                    }
                    (Some(_), None) => t.left.clone(),
                };
                (rest, true)
            }
        },
    }
}

fn lookup_in<'a>(n: &'a Option<Rc<TreeNode>>, key: &MapKey) -> Option<&'a Rc<Expr>> {
    match n {
        None => None,
        Some(t) => match key.cmp(&t.key) {
            Ordering::Less => lookup_in(&t.left, key),
            Ordering::Greater => lookup_in(&t.right, key),
            Ordering::Equal => Some(&t.value),
        },
    }
}

fn collect_in(n: &Option<Rc<TreeNode>>, out: &mut Vec<(MapKey, Rc<Expr>)>) {
    if let Some(t) = n {
        collect_in(&t.left, out);
        out.push((t.key.clone(), t.value.clone()));
        collect_in(&t.right, out);
    }
}

fn collect_in_ref<'a>(n: &'a Option<Rc<TreeNode>>, out: &mut Vec<(MapKey, &'a Rc<Expr>)>) {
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

    pub fn lookup(&self, key: &MapKey) -> Option<&Rc<Expr>> {
        lookup_in(&self.root, key)
    }

    /// Insert or replace; returns the new map (shares subtrees with `self`)
    pub fn insert(&self, key: MapKey, value: Rc<Expr>) -> Self {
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
    pub fn iter(&self) -> Vec<(MapKey, Rc<Expr>)> {
        let mut out = Vec::with_capacity(self.len);
        collect_in(&self.root, &mut out);
        out
    }

    /// Sorted (key order) entries, borrowing the values
    pub fn iter_refs(&self) -> Vec<(MapKey, &Rc<Expr>)> {
        let mut out = Vec::with_capacity(self.len);
        collect_in_ref(&self.root, &mut out);
        out
    }
}

/// `Expr`'s structural equality ignores `sloc` and compares doubles by bits,
/// so it is exactly the value equality a map needs.
impl PartialEq for PMap {
    fn eq(&self, other: &Self) -> bool {
        self.len == other.len
            && self
                .iter_refs()
                .into_iter()
                .zip(other.iter_refs())
                .all(|((k1, v1), (k2, v2))| k1 == k2 && v1 == v2)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ast::Expr;
    use alloc::string::String;
    use alloc::vec;

    fn t(s: &str) -> Rc<Expr> {
        Rc::new(Expr::text(Rc::from(s), crate::SLoc::unknown()))
    }

    fn txt(n: &Rc<Expr>) -> String {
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

    /// Deterministic xorshift, so the stress test is reproducible without a
    /// `rand` dependency.
    struct Rng(u64);

    impl Rng {
        fn next(&mut self) -> u64 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            self.0
        }
    }

    /// Assert the AVL invariants (exact heights, balance factor within ±1) and
    /// return the subtree height.
    fn check_avl(n: &Option<Rc<TreeNode>>) -> u8 {
        let t = match n {
            None => return 0,
            Some(t) => t,
        };
        let lh = check_avl(&t.left);
        let rh = check_avl(&t.right);
        assert_eq!(t.height, 1 + lh.max(rh), "height wrong at {:?}", t.key);
        let bf = lh as i8 - rh as i8;
        assert!(bf.abs() <= 1, "balance factor {bf} at {:?}", t.key);
        t.height
    }

    #[test]
    fn delete_keeps_avl_invariants() {
        // `insert 1,3,4,2` then `delete 3` used to leave node 4 at bf 2: the
        // spliced node was returned without the rebalance the recursive arms
        // do.
        let mut m = PMap::new();
        for k in [1u64, 3, 4, 2] {
            m = m.insert(MapKey::Natural(k), t("v"));
        }
        m = m.delete(&MapKey::Natural(3));
        check_avl(&m.root);

        let mut rng = Rng(0x2545_f491_4f6c_dd1d);
        let mut m = PMap::new();
        let mut live: Vec<u64> = Vec::new();
        for _ in 0..2000 {
            let k = rng.next() % 128;
            if rng.next().is_multiple_of(3) {
                m = m.delete(&MapKey::Natural(k));
                live.retain(|&x| x != k);
            } else {
                m = m.insert(MapKey::Natural(k), t("v"));
                if !live.contains(&k) {
                    live.push(k);
                }
            }
            check_avl(&m.root);
            assert_eq!(m.len(), live.len());
        }
        for k in &live {
            assert!(m.lookup(&MapKey::Natural(*k)).is_some());
        }
    }

    #[test]
    fn equality_is_structural() {
        let a = PMap::new()
            .insert(MapKey::Text(Rc::from("k")), t("1"))
            .insert(MapKey::Natural(2), t("2"));
        let b = PMap::new()
            .insert(MapKey::Natural(2), t("2"))
            .insert(MapKey::Text(Rc::from("k")), t("1"));
        assert_eq!(a, b);
        // Same printed form, different structure: `1` vs `1 + 0` is not
        // equality, and neither is a different key set.
        let c = a.insert(MapKey::Natural(2), t("3"));
        assert_ne!(a, c);
        assert_ne!(a, a.delete(&MapKey::Natural(2)));
    }
}
