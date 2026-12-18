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
    // Hole parent rejects adopt.
    let orphan = Tree::with_lifetime("x", 10);
    assert!(matches!(t.adopt(&a, orphan), Err(Error::DeadNode { .. })));
    // Living root accepts; subtree lives on under the new parent.
    let new_path = t.adopt(&Path::root(), sub).unwrap();
    assert_eq!(t.get(&new_path).unwrap(), &"a");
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
