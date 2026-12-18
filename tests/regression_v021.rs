//! Regression tests for the v0.2.1 defect fixes:
//! 1. `Node` iterative drop (panic in `Tree::map` on a deep tree
//!    must unwind, not abort with a stack overflow),
//! 2. `audit` compares the inside of both-hole skeletons,
//! 3. extra hole children get no `OnlyIn*` report,
//! 4. `Cursor::across` failures normalize to `OutOfBounds`,
//! 5. `adopt` precedence: `DeadSubtree` before parent validation.

use letless::{AuditMismatch, Error, Path, Shape, Tree};

// ------------------------------------------------------------------
// Defect 1: deep drop on every path, including panic unwinding.
// ------------------------------------------------------------------

#[test]
fn deep_map_panic_unwinds_without_aborting() {
    const DEPTH: usize = 100_000;
    let mut shape = Shape::with_lifetime(1i32, 10_000);
    for _ in 0..DEPTH {
        shape = Shape::node(1, 10_000, vec![shape]);
    }
    let tree = Tree::ingest(shape);
    assert_eq!(tree.coverage().total, DEPTH + 1);

    let mut calls = 0usize;
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let _mapped = tree.map(|v| {
            calls += 1;
            if calls >= 50_000 {
                panic!("intentional panic inside map closure");
            }
            v
        });
    }));
    // The panic must be caught here; if the unwinding drop of the
    // deep nodes recursed, the process would have aborted with a
    // stack overflow (SIGABRT) before reaching this assertion.
    assert!(result.is_err(), "map closure panic must be catchable");
    assert_eq!(calls, 50_000);
}

// ------------------------------------------------------------------
// Defect 2: audit compares structure inside both-hole skeletons.
// ------------------------------------------------------------------

#[test]
fn audit_both_hole_skeletons_with_different_totals_are_not_clean() {
    // self: root alive; child [0] is a hole skeleton with 2 hole
    // children (total 4). other: same, but the skeleton has only
    // 1 hole child (total 3).
    let a = Tree::ingest(Shape::node(
        1,
        100,
        vec![Shape::node(2, 0, vec![Shape::leaf(4), Shape::leaf(5)])],
    ));
    let b = Tree::ingest(Shape::node(
        1,
        100,
        vec![Shape::node(2, 0, vec![Shape::leaf(4)])],
    ));
    assert_eq!(a.coverage().total, 4);
    assert_eq!(b.coverage().total, 3);

    let report = a.audit(&b);
    assert!(
        !report.is_clean(),
        "differing hole-skeleton structure must not be clean: {report:?}"
    );
    assert!(report
        .mismatches
        .contains(&AuditMismatch::StructureDiffers {
            path: Path::from_slice(&[0]),
            self_children: 2,
            other_children: 1,
        }));
    // The extra skeleton child is a hole, so no OnlyIn* entries.
    assert!(
        report.mismatches.iter().all(|m| !matches!(
            m,
            AuditMismatch::OnlyInSelf { .. } | AuditMismatch::OnlyInOther { .. }
        )),
        "hole extras must not produce OnlyIn*: {:?}",
        report.mismatches
    );

    // Symmetric direction also reports StructureDiffers.
    let reverse = b.audit(&a);
    assert!(!reverse.is_clean());
    assert!(reverse
        .mismatches
        .contains(&AuditMismatch::StructureDiffers {
            path: Path::from_slice(&[0]),
            self_children: 1,
            other_children: 2,
        }));
}

#[test]
fn audit_identical_hole_skeletons_are_clean() {
    let make = || {
        Tree::ingest(Shape::node(
            1,
            100,
            vec![Shape::node(2, 0, vec![Shape::leaf(4), Shape::leaf(5)])],
        ))
    };
    let report = make().audit(&make());
    assert!(report.is_clean(), "mismatches: {:?}", report.mismatches);
}

// ------------------------------------------------------------------
// Defect 3: OnlyIn* only for living extra children.
// ------------------------------------------------------------------

#[test]
fn audit_extra_hole_child_gets_no_only_in() {
    // Both roots alive; `b` has one extra child, but it is a hole.
    let a = Tree::ingest(Shape::node(1, 100, vec![Shape::leaf(2)]));
    let b = Tree::ingest(Shape::node(
        1,
        100,
        vec![Shape::leaf(2), Shape::with_lifetime(99, 0)],
    ));
    assert_eq!(b.coverage().total, 3);
    assert!(b.is_hole(&Path::from_slice(&[1])));

    let report = a.audit(&b);
    assert_eq!(
        report.mismatches,
        vec![AuditMismatch::StructureDiffers {
            path: Path::root(),
            self_children: 1,
            other_children: 2,
        }],
        "extra hole child must be reported by StructureDiffers alone"
    );
    let reverse = b.audit(&a);
    assert_eq!(
        reverse.mismatches,
        vec![AuditMismatch::StructureDiffers {
            path: Path::root(),
            self_children: 2,
            other_children: 1,
        }]
    );

    // Control: an extra *living* child still gets an OnlyIn* entry.
    let c = Tree::ingest(Shape::node(1, 100, vec![Shape::leaf(2), Shape::leaf(3)]));
    let report_alive = a.audit(&c);
    assert!(report_alive
        .mismatches
        .contains(&AuditMismatch::OnlyInOther {
            path: Path::from_slice(&[1])
        }));
}

// ------------------------------------------------------------------
// Defect 4: Cursor::across failure normalization.
// ------------------------------------------------------------------

#[test]
fn cursor_across_under_hole_skeleton_normalizes_both_directions() {
    // Root expires: the whole tree becomes a hole skeleton
    // (root hole with two hole children).
    let mut t = Tree::with_lifetime("root", 1);
    let a = t.insert_child(&Path::root(), "a", 100).unwrap();
    let b = t.insert_child(&Path::root(), "b", 100).unwrap();
    t.advance(1);
    assert!(t.is_hole(&Path::root()));
    assert_eq!(t.coverage().total, 3);

    // + direction: target [2] does not exist; path resolution
    // through the hole root would report `Hole` at the root, but
    // `across` must normalize it to `OutOfBounds` at the target.
    let mut cur = t.cursor_at(&a).unwrap();
    assert_eq!(
        cur.across(2),
        Err(Error::OutOfBounds {
            path: Path::from_slice(&[2])
        })
    );
    assert_eq!(cur.path(), &a, "cursor must not move on failure");

    let mut cur_b = t.cursor_at(&b).unwrap();
    assert_eq!(
        cur_b.across(1),
        Err(Error::OutOfBounds {
            path: Path::from_slice(&[2])
        })
    );
    assert_eq!(cur_b.path(), &b);

    // - direction: moving before the first sibling is likewise
    // `OutOfBounds` (never `Hole`), and the cursor does not move.
    let mut cur_a = t.cursor_at(&a).unwrap();
    assert!(matches!(cur_a.across(-1), Err(Error::OutOfBounds { .. })));
    assert_eq!(cur_a.path(), &a);
    assert!(matches!(cur_b.across(-2), Err(Error::OutOfBounds { .. })));
    assert_eq!(cur_b.path(), &b);

    // Sanity: moving to an existing (hole) sibling still succeeds.
    let mut cur_ok = t.cursor_at(&a).unwrap();
    cur_ok.across(1).unwrap();
    assert_eq!(cur_ok.path(), &b);
}

// ------------------------------------------------------------------
// Item 5 (documentation-pinned behaviour): adopt precedence.
// ------------------------------------------------------------------

#[test]
fn adopt_dead_subtree_takes_precedence_over_invalid_parent() {
    let mut t = Tree::with_lifetime("root", 100);
    let child = t.insert_child(&Path::root(), "c", 100).unwrap();

    // Parent path does not exist AND subtree is a hole:
    // DeadSubtree wins.
    let hole_tree: Tree<&'static str> = Tree::hole();
    let err = t.adopt(&Path::from_slice(&[99]), hole_tree).unwrap_err();
    assert!(err.is_dead_subtree());
    assert_eq!(err.error(), None);
    assert!(err.into_subtree().is_hole(&Path::root()));

    // Parent is a hole AND subtree is a hole: DeadSubtree wins.
    let detached = t.detach(&child).unwrap();
    assert_eq!(detached.get(&Path::root()).unwrap(), &"c");
    let hole_tree2: Tree<&'static str> = Tree::hole();
    let err2 = t.adopt(&child, hole_tree2).unwrap_err();
    assert!(err2.is_dead_subtree());
    assert_eq!(err2.error(), None);
}
