//! Property-style tests for the seven required properties.
//! Randomness is a deterministic LCG — no external crates.

use letless::{Error, Path, Tree};

/// Deterministic pseudo-random generator (Numerical Recipes LCG).
struct Lcg(u64);
impl Lcg {
    fn next_u64(&mut self) -> u64 {
        self.0 = self
            .0
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        self.0 >> 11
    }
    fn below(&mut self, n: u64) -> u64 {
        self.next_u64() % n
    }
}

// Property 1: an expired node is detected as a hole.
#[test]
fn prop1_expired_node_is_hole() {
    let mut t = Tree::with_lifetime("root", 100);
    let c = t.insert_child(&Path::root(), "c", 3).unwrap();
    t.advance(3);
    assert_eq!(t.get(&c), Err(Error::Hole { path: c.clone() }));
    assert!(t.holes().contains(&c));
}

// Property 2: after detach, access via the old parent position fails.
#[test]
fn prop2_detach_old_position_fails() {
    let mut t = Tree::with_lifetime(0, 100);
    let c = t.insert_child(&Path::root(), 42, 100).unwrap();
    let sub = t.detach(&c).unwrap();
    assert_eq!(sub.get(&Path::root()).unwrap(), &42);
    assert!(t.get(&c).is_err());
    assert!(matches!(t.detach(&c), Err(Error::DeadNode { .. })));
}

// Property 3: extend before expiry prolongs life; after expiry it fails.
#[test]
fn prop3_extend_before_and_after_expiry() {
    let mut t = Tree::with_lifetime("root", 100);
    let c = t.insert_child(&Path::root(), "c", 5).unwrap();
    t.extend(&c, 10).unwrap();
    t.advance(10); // would have died at 5 without extension
    assert_eq!(t.get(&c).unwrap(), &"c");
    t.advance(5); // now reaches 15 == extended lifetime
    assert!(t.get(&c).is_err());
    assert!(matches!(t.extend(&c, 1), Err(Error::DeadNode { .. })));
}

// Property 4: when an ancestor expires, descendants become holes too.
#[test]
fn prop4_ancestor_expiry_kills_descendants() {
    let mut t = Tree::with_lifetime("root", 100);
    let mid = t.insert_child(&Path::root(), "mid", 2).unwrap();
    let leaf = t.insert_child(&mid, "leaf", 1000).unwrap();
    let total_before = t.coverage().total;
    t.advance(2);
    assert!(t.get(&mid).is_err());
    // New skeleton semantics: expiry turns the ancestor AND all its
    // descendants into holes, preserving structure. The leaf reports
    // Hole at its own path, is enumerated by holes(), and the total
    // node count does not shrink.
    assert_eq!(t.get(&leaf), Err(Error::Hole { path: leaf.clone() }));
    assert_eq!(t.holes(), vec![mid, leaf.clone()]);
    assert_eq!(t.coverage().total, total_before);
    assert!(!t.is_alive(&leaf));
}

// Property 5: an adopted subtree lives under its new parent and is
// invisible from the original tree position.
#[test]
fn prop5_adopted_subtree_lives_under_new_parent_only() {
    let mut src = Tree::with_lifetime("src", 100);
    let c = src.insert_child(&Path::root(), "moved", 100).unwrap();
    let grandchild_holder = src.insert_child(&c, "gc", 100).unwrap();
    let _ = grandchild_holder;
    let sub = src.detach(&c).unwrap();

    let mut dst = Tree::with_lifetime("dst", 100);
    let new_root = dst.adopt(&Path::root(), sub).unwrap();
    assert_eq!(dst.get(&new_root).unwrap(), &"moved");
    assert_eq!(dst.get(&new_root.child(0)).unwrap(), &"gc");
    // Original tree sees only a hole at the old position.
    assert_eq!(src.get(&c), Err(Error::Hole { path: c.clone() }));
    assert!(src.iter().all(|(_, v)| *v != "moved"));
}

// Property 6: Cursor descend -> ascend is the identity.
#[test]
fn prop6_cursor_descend_ascend_identity() {
    let mut rng = Lcg(0x1234_5678);
    for _ in 0..50 {
        let mut t = Tree::with_lifetime(0u64, 1000);
        let mut parents = vec![Path::root()];
        for i in 1..20u64 {
            let p = parents[(rng.below(parents.len() as u64)) as usize].clone();
            if let Ok(child) = t.insert_child(&p, i, 1000) {
                parents.push(child);
            }
        }
        for p in &parents {
            let mut cur = t.cursor_at(p).unwrap();
            let before = cur.path().clone();
            // Descend into each existing child and come back.
            let mut i = 0;
            while cur.descend(i).is_ok() {
                cur.ascend().unwrap();
                assert_eq!(cur.path(), &before);
                i += 1;
            }
            assert_eq!(cur.path(), &before);
        }
    }
}

// Property 7: iter() never yields holes and yields every living node
// exactly once, over random trees (deterministic LCG).
#[test]
fn prop7_iter_yields_each_living_node_exactly_once() {
    let mut rng = Lcg(0xdead_beef);
    for trial in 0..100 {
        let mut t = Tree::with_lifetime(trial, 10_000);
        let mut parents = vec![Path::root()];
        let n = 1 + rng.below(40);
        for i in 0..n {
            let p = parents[(rng.below(parents.len() as u64)) as usize].clone();
            // Some nodes get short lifetimes so advance() creates holes.
            let life = if rng.below(4) == 0 { 1 } else { 10_000 };
            if let Ok(child) = t.insert_child(&p, i, life) {
                parents.push(child);
            }
        }
        t.advance(1); // kills the short-lived nodes and their subtrees

        let items: Vec<(Path, &u64)> = t.iter().collect();
        // No duplicates.
        let mut paths: Vec<Path> = items.iter().map(|(p, _)| p.clone()).collect();
        let sorted = {
            let mut s = paths.clone();
            s.sort();
            s.dedup();
            s
        };
        assert_eq!(paths.len(), sorted.len(), "duplicate paths in iter()");
        paths.sort();
        // Exactly the living set: count matches coverage, every yielded
        // path is alive, and holes are never yielded.
        let cov = t.coverage();
        assert_eq!(items.len(), cov.alive);
        for (p, _) in &items {
            assert!(t.is_alive(p));
            assert!(!cov.holes.contains(p));
        }
        // iter_holes agrees with holes().
        assert_eq!(t.iter_holes().collect::<Vec<_>>(), t.holes());
    }
}
