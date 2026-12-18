# letless — Design Notes (v0)

## Position

`letless` is the "grammar" counterpart of `mica`. mica works with
vector-valued sheaf sections over the compact cube `[0, 1]^n` and makes
missing regions explicit (`coverage_gaps`), refuses silent overwrites on
overlaps (`glue`), and quantifies inconsistency (`relax`). letless keeps
the same instincts — explicit holes, no silent overwrites, structural
addresses — but its object is a **tree** rather than a sheaf over a cube.

## The five design elements and v0

| # | Element | v0 | Where / why |
| --- | --- | --- | --- |
| 1 | Trees without names (`let`-less) | **Adopted (core)** | `Tree<V>` + `Path`: nodes are addressed only by child-index paths; subtrees are complete values. |
| 2 | Moves | **Adopted (core)** | `detach` / `adopt`. Detach leaves a hole; sibling indices never shift, so outstanding `Path`s remain interpretable. |
| 3 | Lifetime timers (self-destruct) | **Adopted (core)** | `advance` (generations), `extend` (explicit, living nodes only). See semantics below. |
| 4 | Holes and coverage | **Adopted (core)** | `get` distinguishes `Hole` vs `OutOfBounds`; `holes()` enumerates; `coverage()` returns `(total, alive, holes)` — the analogue of mica's `coverage_gaps`. |
| 5 | Cross-dimensional traversal | **Adopted (core)** | `Cursor` zipper: child axis (`descend`/`ascend`), sibling axis (`across`), root (`to_root`), plus depth-first `iter` / `iter_holes`. The generation axis is traversed by combining a cursor position with `advance`: position-in-tree and position-in-lifetime are independent coordinates, and a traversal script can interleave the two. |
| — | Full sheaf gluing (consistency over context overlaps) | **Deferred** | Gluing in mica is exact because sections over box overlaps can be compared pointwise. For letless, "context overlap" (the same subtree viewed/adopted in two places, or two cursors' views agreeing) has no canonical equality/comparison for arbitrary `V`, and v0 has no aliasing: a detached subtree is *moved*, not shared, so there is nothing yet that could disagree. Introducing shared references first would force a `V: PartialEq` (or worse, a merge) contract onto every user. Deferred until a sharing/aliasing model is designed; then glue becomes a checkable consistency condition over shared nodes. |
| — | Natural-transformation combinators | **Deferred** | A natural transformation here would be a family of maps `Tree<V> -> Tree<W>` commuting with restriction (path-prefix) structure. v0 deliberately ships only the object-level operations (move, lifetime, traversal) so the commutation laws can be stated against a stable core; combinators designed before the core settles tend to bake in the wrong variance. `map`-style structure-preserving transforms are the planned first step (see below). |

## Lifetime and hole semantics (decisions)

- **Logical time is generations.** There is no wall-clock in v0.
  `Tree::advance(n)` is the only clock tick, which keeps semantics
  deterministic and testable.
- **Finite by default.** Every node is created with a finite remaining
  lifetime (`Tree::with_lifetime`, `insert_child(..., lifetime)`, or
  `DEFAULT_LIFETIME = 64`). A lifetime of `0` at construction creates a
  hole directly.
- **Expiry is subtree-fatal.** When a node's remaining lifetime reaches
  zero during `advance`, the node becomes a hole **and all descendants
  are destroyed with it**, regardless of their own remaining lifetimes.
  Descendants are not enumerated as separate holes: they cease to exist
  structurally, so paths below a hole are `OutOfBounds`-or-`Hole` via
  the ancestor — `get` on such a path reports the hole at the ancestor
  position only through `holes()`; the descendant path itself fails
  because the subtree is gone. (In the implementation, children are
  cleared on death, so a descendant path is out of bounds.)
- **Extension is explicit and one-way.** `extend(path, extra)` works
  only on living nodes and uses saturating addition. There is no
  implicit refresh (e.g. accessing a node does not extend it), and no
  resurrection: `extend` on a hole fails with `Error::DeadNode`.
- **Holes are placeholders, not removals.** Both expiry and `detach`
  replace a node with a hole placeholder that keeps its slot in the
  parent's child list. Sibling indices therefore never shift; a `Path`
  obtained before a move/expiry still addresses the same slot and now
  reports `Hole`. This mirrors mica's stance that missing regions are
  reported, not silently closed up.
- **Root is not special, except for `ascend`/`across`.** The root can
  expire, be extended, and be detached (leaving a hole-root tree).
  `Cursor::ascend` and `Cursor::across` at the root fail with
  `Error::OutOfBounds` and do not move the cursor.
- **Detached trees restart their clock.** A tree returned by `detach`
  has `generation() == 0`; its nodes keep their remaining lifetimes.
  `adopt` preserves the subtree's remaining lifetimes unchanged.
- **Errors are distinguished by meaning.** `Hole` (addressed a hole),
  `OutOfBounds` (addressed nothing / illegal move), `DeadNode`
  (operation requires a living node). `Error` is hand-written
  (`Display` + `std::error::Error`), zero dependencies.

## Future extensions

- **Gluing**: once a sharing model exists (e.g. an explicitly shared
  subtree handle), define overlap-consistency checks in mica's `glue`
  spirit — disagreement is an error carrying the conflicting paths,
  never a silent last-write-wins.
- **Natural transformations**: structure-preserving `map` over values,
  then transformations between tree shapes that commute with
  path-prefix restriction, with the commutation stated as property
  tests.
- **Real-time timers**: an optional mapping from generations to wall
  clock durations at the application layer. The core stays logical:
  real time would be an adapter that calls `advance`, not a change to
  node semantics, so determinism of the core is preserved.
