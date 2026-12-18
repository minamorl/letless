//! Tests for the scraping layer: Shape, ingest, Tree::map, audit,
//! plus deep-tree stack safety.

use letless::{AuditMismatch, Path, Shape, Tree};

fn sample_shape() -> Shape<i32> {
    Shape::node(
        1,
        100,
        vec![
            Shape::node(2, 100, vec![Shape::leaf(4)]),
            Shape::with_lifetime(3, 100),
        ],
    )
}

#[test]
fn ingest_preserves_structure_and_lifetimes() {
    let t = Tree::ingest(sample_shape());
    assert_eq!(t.get(&Path::root()).unwrap(), &1);
    assert_eq!(t.get(&Path::from_slice(&[0])).unwrap(), &2);
    assert_eq!(t.get(&Path::from_slice(&[0, 0])).unwrap(), &4);
    assert_eq!(t.get(&Path::from_slice(&[1])).unwrap(), &3);
    assert_eq!(t.remaining(&Path::root()).unwrap(), 100);
    assert_eq!(
        t.remaining(&Path::from_slice(&[0, 0])).unwrap(),
        letless::DEFAULT_LIFETIME
    );
    assert_eq!(t.coverage().total, 4);
    assert_eq!(t.coverage().alive, 4);
    assert_eq!(t.generation(), 0);
}

#[test]
fn ingest_zero_lifetime_becomes_hole_skeleton() {
    let shape = Shape::node(1, 100, vec![Shape::node(2, 0, vec![Shape::leaf(4)])]);
    let t = Tree::ingest(shape);
    let mid = Path::from_slice(&[0]);
    let leaf = Path::from_slice(&[0, 0]);
    assert_eq!(t.holes(), vec![mid, leaf]);
    assert_eq!(t.coverage().total, 3);
    assert_eq!(t.coverage().alive, 1);
}

#[test]
fn ingest_and_map_commute() {
    let shape = sample_shape();
    let via_tree = Tree::ingest(shape.clone()).map(|v| v * 10);
    let via_shape = Tree::ingest(shape.map(|v| v * 10));
    assert_eq!(via_tree, via_shape);
    assert_eq!(via_tree.get(&Path::from_slice(&[0, 0])).unwrap(), &40);
}

#[test]
fn ingest_detach_matches_ingest_of_subshape() {
    let shape = sample_shape();
    let p = Path::from_slice(&[0]);
    let mut t = Tree::ingest(shape.clone());
    let detached = t.detach(&p).unwrap();
    let expected = Tree::ingest(shape.subshape(&p).unwrap().clone());
    assert_eq!(detached, expected);
}

#[test]
fn shape_map_and_subshape() {
    let shape = sample_shape().map(|v| v + 100);
    assert_eq!(shape.subshape(&Path::from_slice(&[1])).unwrap().value, 103);
    assert!(shape.subshape(&Path::from_slice(&[9])).is_none());
}

#[test]
fn tree_map_preserves_structure_lifetimes_and_generation() {
    let mut t = Tree::ingest(sample_shape());
    t.advance(5);
    let mapped = t.map(|v| v.to_string());
    assert_eq!(mapped.generation(), 5);
    assert_eq!(mapped.remaining(&Path::root()).unwrap(), 95);
    assert_eq!(mapped.get(&Path::from_slice(&[1])).unwrap(), "3");
    assert_eq!(mapped.coverage().total, 4);
}

#[test]
fn audit_identical_trees_is_clean() {
    let a = Tree::ingest(sample_shape());
    let b = Tree::ingest(sample_shape());
    let report = a.audit(&b);
    assert!(report.is_clean(), "mismatches: {:?}", report.mismatches);
    assert_eq!(report.compared, 4);
    assert_eq!(report.agreements, 4);
}

#[test]
fn audit_detects_value_differs() {
    let a = Tree::ingest(sample_shape());
    let mut other_shape = sample_shape();
    other_shape.children[1].value = 99;
    let b = Tree::ingest(other_shape);
    let report = a.audit(&b);
    assert!(!report.is_clean());
    assert_eq!(
        report.mismatches,
        vec![AuditMismatch::ValueDiffers {
            path: Path::from_slice(&[1])
        }]
    );
}

#[test]
fn audit_detects_only_in_self_for_expired_subtree() {
    let a = Tree::ingest(sample_shape());
    // Same observation, but in `b` the [0] subtree has expired.
    let mut shape_b = sample_shape();
    shape_b.children[0].lifetime = 1;
    shape_b.children[0].children[0].lifetime = 1;
    let mut b = Tree::ingest(shape_b);
    b.advance(1);
    let report = a.audit(&b);
    // Reported once, at the root of the expired region — the leaf
    // inside it is not enumerated separately.
    assert_eq!(
        report.mismatches,
        vec![AuditMismatch::OnlyInSelf {
            path: Path::from_slice(&[0])
        }]
    );
    // Symmetric direction reports OnlyInOther.
    let reverse = b.audit(&a);
    assert_eq!(
        reverse.mismatches,
        vec![AuditMismatch::OnlyInOther {
            path: Path::from_slice(&[0])
        }]
    );
}

#[test]
fn audit_detects_structure_differs() {
    let a = Tree::ingest(sample_shape());
    let mut shape_b = sample_shape();
    shape_b.children.push(Shape::leaf(5));
    let b = Tree::ingest(shape_b);
    let report = a.audit(&b);
    assert!(report
        .mismatches
        .contains(&AuditMismatch::StructureDiffers {
            path: Path::root(),
            self_children: 2,
            other_children: 3,
        }));
    // The extra child root is also reported as OnlyInOther.
    assert!(report.mismatches.contains(&AuditMismatch::OnlyInOther {
        path: Path::from_slice(&[2])
    }));
}

#[test]
fn deep_chain_survives_advance_coverage_map_audit_and_drop() {
    const DEPTH: usize = 100_000;
    let mut shape = Shape::with_lifetime(1i32, 10_000);
    for _ in 0..DEPTH {
        shape = Shape::node(1, 10_000, vec![shape]);
    }
    let mut tree = Tree::ingest(shape);
    assert_eq!(tree.coverage().total, DEPTH + 1);
    tree.advance(1);
    assert_eq!(tree.coverage().total, DEPTH + 1);
    assert_eq!(tree.coverage().alive, DEPTH + 1);
    assert!(tree.holes().is_empty());
    // Audit against itself: two references to the same tree.
    let report = tree.audit(&tree);
    assert!(report.is_clean());
    assert_eq!(report.compared, DEPTH + 1);
    let mapped = tree.map(|v| v + 1);
    assert_eq!(mapped.coverage().total, DEPTH + 1);
    assert_eq!(mapped.get(&Path::root()).unwrap(), &2);
    // `mapped` drops here (iterative Drop); `tree` was consumed
    // by `map`, whose input drop is likewise iterative.
    drop(mapped);
}

#[test]
fn deep_shape_drop_is_iterative() {
    const DEPTH: usize = 100_000;
    let mut shape = Shape::leaf(1i32);
    for _ in 0..DEPTH {
        shape = Shape::node(1, 10_000, vec![shape]);
    }
    drop(shape);
}
