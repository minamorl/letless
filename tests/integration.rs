use letless::{Error, Path, Tree};

fn sample() -> (Tree<&'static str>, Path, Path) {
    let mut t = Tree::with_lifetime("root", 100);
    let a = t.insert_child(&Path::root(), "a", 100).unwrap();
    let b = t.insert_child(&Path::root(), "b", 100).unwrap();
    (t, a, b)
}

#[test]
fn get_and_paths() {
    let (t, a, b) = sample();
    assert_eq!(t.get(&a).unwrap(), &"a");
    assert_eq!(t.get(&b).unwrap(), &"b");
    assert_eq!(a, Path::from_slice(&[0]));
    assert_eq!(b, Path::from_slice(&[1]));
}

#[test]
fn detach_leaves_hole_and_siblings_do_not_shift() {
    let (mut t, a, b) = sample();
    let sub = t.detach(&a).unwrap();
    assert_eq!(sub.get(&Path::root()).unwrap(), &"a");
    assert_eq!(t.get(&a), Err(Error::Hole { path: a.clone() }));
    // Sibling b keeps its original path.
    assert_eq!(t.get(&b).unwrap(), &"b");
    assert_eq!(t.holes(), vec![a]);
}

#[test]
fn adopt_under_living_and_reject_hole_parent() {
    let (mut t, a, _b) = sample();
    let sub = t.detach(&a).unwrap();
    // Hole parent rejects adopt; the subtree comes back in the error.
    let orphan = Tree::with_lifetime("x", 10);
    let err = t.adopt(&a, orphan).unwrap_err();
    assert!(!err.is_dead_subtree());
    assert_eq!(err.error(), Some(&Error::DeadNode { path: a.clone() }));
    let recovered = err.into_subtree();
    assert_eq!(recovered.get(&Path::root()).unwrap(), &"x");
    // Living root accepts; subtree lives on under the new parent.
    let new_path = t.adopt(&Path::root(), sub).unwrap();
    assert_eq!(t.get(&new_path).unwrap(), &"a");
}

// Regression (defect C/D): a failed adopt returns the subtree, which
// can be retried under a different parent; a hole subtree fails in a
// way distinguishable from a parent-side failure and carries no
// path into this tree.
#[test]
fn adopt_failure_returns_subtree_for_retry() {
    let (mut t, a, _b) = sample();
    let sub = t.detach(&a).unwrap();
    let err = t.adopt(&a, sub).unwrap_err(); // parent `a` is a hole
    let sub = err.into_subtree();
    let new_path = t.adopt(&Path::root(), sub).unwrap();
    assert_eq!(t.get(&new_path).unwrap(), &"a");
}

#[test]
fn adopt_hole_subtree_is_distinguishable() {
    let (mut t, _a, _b) = sample();
    let hole_tree: Tree<&'static str> = Tree::hole();
    let err = t.adopt(&Path::root(), hole_tree).unwrap_err();
    assert!(err.is_dead_subtree());
    assert_eq!(err.error(), None);
    let recovered = err.into_subtree();
    assert!(recovered.is_hole(&Path::root()));
}

// Regression (defect A): expiry leaves a hole skeleton.
#[test]
fn expired_ancestor_descendants_report_their_own_hole() {
    let mut t = Tree::with_lifetime("root", 100);
    let mid = t.insert_child(&Path::root(), "mid", 2).unwrap();
    let leaf = t.insert_child(&mid, "leaf", 1000).unwrap();
    let total_before = t.coverage().total;
    t.advance(2);
    // (a) descendant get reports Hole at the descendant's own path.
    assert_eq!(t.get(&leaf), Err(Error::Hole { path: leaf.clone() }));
    assert_eq!(t.get(&mid), Err(Error::Hole { path: mid.clone() }));
    // (c) holes() enumerates descendants too.
    assert_eq!(t.holes(), vec![mid.clone(), leaf.clone()]);
    assert_eq!(
        t.iter_holes().collect::<Vec<_>>(),
        vec![mid.clone(), leaf.clone()]
    );
    // (d) total does not shrink across advance.
    assert_eq!(t.coverage().total, total_before);
    assert_eq!(t.coverage().total, 3);
    assert_eq!(t.coverage().alive, 1);
}

// Regression (defect A): a path below a detach hole reports the
// detach position's hole (the subtree was moved away).
#[test]
fn detached_ancestor_descendant_reports_detach_hole() {
    let mut t = Tree::with_lifetime("root", 100);
    let mid = t.insert_child(&Path::root(), "mid", 100).unwrap();
    let leaf = t.insert_child(&mid, "leaf", 100).unwrap();
    let _sub = t.detach(&mid).unwrap();
    // (b) descendant path resolves to the hole at the detach point.
    assert_eq!(t.get(&leaf), Err(Error::Hole { path: mid.clone() }));
    assert_eq!(t.get(&mid), Err(Error::Hole { path: mid.clone() }));
    // The detach hole is a single childless hole.
    assert_eq!(t.holes(), vec![mid.clone()]);
    assert_eq!(t.coverage().total, 2);
}

// Regression (defect B): extreme Cursor::across deltas return
// OutOfBounds without panicking and without moving the cursor.
#[test]
fn cursor_across_extreme_deltas_do_not_panic() {
    let (t, a, _b) = sample();
    let mut cur = t.cursor_at(&a).unwrap();
    assert!(matches!(
        cur.across(isize::MAX),
        Err(Error::OutOfBounds { .. })
    ));
    assert_eq!(cur.path(), &a);
    assert!(matches!(
        cur.across(isize::MIN),
        Err(Error::OutOfBounds { .. })
    ));
    assert_eq!(cur.path(), &a);
}

#[test]
fn advance_kills_and_extend_rules() {
    let mut t = Tree::with_lifetime("root", 10);
    let c = t.insert_child(&Path::root(), "c", 3).unwrap();
    t.extend(&c, 5).unwrap();
    assert_eq!(t.remaining(&c).unwrap(), 8);
    t.advance(8);
    assert_eq!(t.get(&c), Err(Error::Hole { path: c.clone() }));
    assert!(matches!(t.extend(&c, 1), Err(Error::DeadNode { .. })));
}

#[test]
fn cursor_movements() {
    let (t, a, b) = sample();
    let mut cur = t.cursor();
    cur.descend(0).unwrap();
    assert_eq!(cur.path(), &a);
    cur.across(1).unwrap();
    assert_eq!(cur.path(), &b);
    cur.across(-1).unwrap();
    assert_eq!(cur.path(), &a);
    cur.ascend().unwrap();
    assert_eq!(cur.path(), &Path::root());
    assert!(cur.ascend().is_err());
    cur.descend(1).unwrap();
    cur.to_root();
    assert_eq!(cur.path(), &Path::root());
}

#[test]
fn coverage_counts() {
    let (mut t, a, _b) = sample();
    let _ = t.detach(&a).unwrap();
    let cov = t.coverage();
    assert_eq!(cov.total, 3);
    assert_eq!(cov.alive, 2);
    assert_eq!(cov.hole_count(), 1);
    assert_eq!(cov.holes, t.holes());
    assert_eq!(t.iter_holes().collect::<Vec<_>>(), t.holes());
}

#[test]
fn zero_lifetime_root_is_hole() {
    let t: Tree<i32> = Tree::with_lifetime(1, 0);
    assert!(t.is_hole(&Path::root()));
    assert_eq!(t.holes(), vec![Path::root()]);
}
