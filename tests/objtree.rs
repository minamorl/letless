//! Law-style tests for the universal object node (`obj` module):
//! self-destruct as part of every node, doom as a hard deadline,
//! and doom re-basing across detach/adopt. See
//! `docs/all-objects-tree.md`.

use letless::obj::{ObjAdoptError, ObjError, ObjTree};
use letless::{Error, Path};

/// Law: there is no way to hold a living node without a doom.
/// Every constructor path attaches one.
#[test]
fn every_living_node_carries_a_doom() {
    let mut tree = ObjTree::new("root", 10);
    let a = tree.insert_child(&Path::root(), "a", 5).unwrap();
    let b = tree
        .insert_child_with_doom(&Path::root(), "b", 50, 7)
        .unwrap();
    let c = tree.insert_child_default(&Path::root(), "c").unwrap();
    for path in [&Path::root(), &a, &b, &c] {
        assert!(
            tree.doom(path).unwrap().is_some(),
            "living node at {path} has no doom"
        );
    }
    // Default construction grants zero headroom: doom == birth + lifetime.
    assert_eq!(tree.doom(&Path::root()).unwrap(), Some(10));
    assert_eq!(tree.doom(&a).unwrap(), Some(5));
    // Explicit doom is kept as given.
    assert_eq!(tree.doom(&b).unwrap(), Some(7));
}

/// Law: doom kills even when the remaining lifetime has not run out.
#[test]
fn doom_kills_even_with_remaining_left() {
    let mut tree = ObjTree::with_doom("root", 100, 5).unwrap();
    tree.advance(4);
    assert!(tree.is_alive(&Path::root()));
    assert_eq!(tree.remaining(&Path::root()).unwrap(), 96);
    tree.advance(1);
    assert!(tree.is_hole(&Path::root()));
    assert_eq!(
        tree.get(&Path::root()),
        Err(Error::Hole { path: Path::root() })
    );
}

/// Law: a node cannot be born already past its deadline.
#[test]
fn doom_must_be_in_the_future_at_birth() {
    assert!(matches!(
        ObjTree::with_doom("x", 10, 0),
        Err(ObjError::DoomNotInFuture { .. })
    ));
    let mut tree = ObjTree::new("root", 100);
    tree.advance(10);
    assert!(matches!(
        tree.insert_child_with_doom(&Path::root(), "late", 5, 10),
        Err(ObjError::DoomNotInFuture {
            deadline: 10,
            generation: 10
        })
    ));
}

/// Law: extend is capped by doom; the deadline never moves.
#[test]
fn extend_cannot_cross_doom() {
    // lifetime 3, doom 5: headroom is exactly 2.
    let mut tree = ObjTree::with_doom("root", 3, 5).unwrap();
    tree.extend(&Path::root(), 2).unwrap();
    assert_eq!(tree.remaining(&Path::root()).unwrap(), 5);
    assert_eq!(
        tree.extend(&Path::root(), 1),
        Err(ObjError::ExtendBeyondDoom {
            path: Path::root(),
            deadline: 5
        })
    );
    // A zero-headroom node cannot be extended at all.
    let mut strict = ObjTree::new("strict", 4);
    assert!(matches!(
        strict.extend(&Path::root(), 1),
        Err(ObjError::ExtendBeyondDoom { .. })
    ));
    // Extending a hole is still the core DeadNode error.
    let mut dead = ObjTree::new("dead", 1);
    dead.advance(1);
    assert_eq!(
        dead.extend(&Path::root(), 1),
        Err(ObjError::Core(Error::DeadNode { path: Path::root() }))
    );
}

/// Law (carried over): expiry leaves a skeleton and coverage totals
/// do not shrink — for doom-deaths exactly as for lifetime-deaths.
#[test]
fn doom_death_leaves_skeleton_and_total_is_stable() {
    let mut tree = ObjTree::with_doom("root", 100, 3).unwrap();
    let child = tree.insert_child(&Path::root(), "child", 100).unwrap();
    let grandchild = tree.insert_child(&child, "grandchild", 100).unwrap();
    let before = tree.coverage();
    assert_eq!(before.total, 3);
    assert_eq!(before.alive, 3);

    tree.advance(3); // root's doom: the whole subtree goes down.
    let after = tree.coverage();
    assert_eq!(after.total, before.total, "coverage total must not shrink");
    assert_eq!(after.alive, 0);
    assert_eq!(after.hole_count(), 3);
    assert_eq!(
        tree.holes(),
        vec![Path::root(), child.clone(), grandchild.clone()]
    );
    // Descendants are addressable holes, not missing paths.
    assert_eq!(tree.get(&grandchild), Err(Error::Hole { path: grandchild }));
}

/// Law (carried over): a lifetime-death in the middle leaves the
/// rest of the tree standing, exactly as in the core Tree.
#[test]
fn lifetime_death_still_leaves_a_single_hole() {
    let mut tree = ObjTree::new("root", 10);
    let child = tree.insert_child(&Path::root(), "child", 2).unwrap();
    tree.advance(2);
    assert!(tree.is_alive(&Path::root()));
    assert!(tree.is_hole(&child));
    let cov = tree.coverage();
    assert_eq!(cov.total, 2);
    assert_eq!(cov.alive, 1);
}

/// Law: detach re-bases doom onto the detached tree's own clock.
#[test]
fn detach_rebases_doom() {
    let mut tree = ObjTree::new("root", 1_000);
    tree.advance(10);
    // Born at generation 10: soft lifetime 50, hard deadline at 40.
    let child = tree
        .insert_child_with_doom(&Path::root(), "child", 50, 40)
        .unwrap();
    let mut detached = tree.detach(&child).unwrap();
    assert_eq!(detached.generation(), 0);
    // Deadline re-based: 40 - 10 = 30 on the detached clock.
    assert_eq!(detached.doom(&Path::root()).unwrap(), Some(30));
    assert_eq!(detached.remaining(&Path::root()).unwrap(), 50);
    detached.advance(29);
    assert!(detached.is_alive(&Path::root()));
    assert_eq!(detached.remaining(&Path::root()).unwrap(), 21);
    detached.advance(1); // generation 30: doom, with 20 to spare.
    assert!(detached.is_hole(&Path::root()));
}

/// Law: adopt re-bases doom onto the adopting tree's clock, and a
/// failed adopt hands the subtree back (no silent loss).
#[test]
fn adopt_rebases_doom_and_never_loses_the_subtree() {
    let source = ObjTree::with_doom("guest", 50, 20).unwrap();

    let mut host = ObjTree::new("host", 10_000);
    host.advance(100);
    let path = host.adopt(&Path::root(), source).unwrap();
    // Deadline re-based: 20 + 100 = 120 on the host clock.
    assert_eq!(host.doom(&path).unwrap(), Some(120));
    host.advance(19);
    assert!(host.is_alive(&path));
    host.advance(1); // generation 120: doom, remaining is still 30.
    assert!(host.is_hole(&path));
    assert_eq!(
        host.remaining(&path),
        Err(Error::DeadNode { path: path.clone() })
    );

    // Failed adoption returns the subtree intact.
    let guest = ObjTree::new("guest2", 5);
    let mut dead_host = ObjTree::new("dead", 1);
    dead_host.advance(1);
    match dead_host.adopt(&Path::root(), guest) {
        Err(ObjAdoptError::Parent { error, subtree }) => {
            assert_eq!(error, Error::DeadNode { path: Path::root() });
            assert_eq!(subtree.get(&Path::root()).unwrap(), &"guest2");
        }
        other => panic!("expected Parent failure, got {other:?}"),
    }
}

/// Law: map preserves doom and remaining; transformation cannot
/// launder a node's terms away.
#[test]
fn map_preserves_doom() {
    let mut tree = ObjTree::with_doom(1, 50, 20).unwrap();
    let child = tree.insert_child(&Path::root(), 2, 30).unwrap();
    let mapped = tree.map(|v| v * 10);
    assert_eq!(mapped.get(&Path::root()).unwrap(), &10);
    assert_eq!(mapped.get(&child).unwrap(), &20);
    assert_eq!(mapped.doom(&Path::root()).unwrap(), Some(20));
    assert_eq!(mapped.doom(&child).unwrap(), Some(30));
    assert_eq!(mapped.remaining(&child).unwrap(), 30);
}

/// Law: leak accounting — living nodes are listed until each has
/// died by its own terms; a fully expired tree leaks nothing.
#[test]
fn leak_paths_track_living_nodes_until_they_die_by_their_terms() {
    let mut tree = ObjTree::new("root", 5);
    let child = tree.insert_child(&Path::root(), "child", 3).unwrap();
    assert_eq!(tree.leak_paths(), vec![Path::root(), child.clone()]);
    tree.advance(3); // child dies by its lifetime; root still lives.
    assert_eq!(tree.leak_paths(), vec![Path::root()]);
    tree.advance(2); // root dies by its lifetime (== its doom).
    assert!(tree.leak_paths().is_empty());
}
