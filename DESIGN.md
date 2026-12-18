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
| — | Natural-transformation combinators | **Deferred** | A natural transformation here would be a family of maps `Tree<V> -> Tree<W>` commuting with restriction (path-prefix) structure. v0 deliberately ships only the object-level operations (move, lifetime, traversal) so the commutation laws can be stated against a stable core; combinators designed before the core settles tend to bake in the wrong variance. `map`-style structure-preserving transforms are the planned first step (see below). **Update (v0.2):** this first step has landed — see "Scraping layer" below: `Tree::map`, `Shape`, `Tree::ingest`, and `Tree::audit` as a first glue check between two observations. |

## Lifetime and hole semantics (decisions, v0.2)

- **Logical time is generations.** There is no wall-clock in the core.
  `Tree::advance(n)` is the only clock tick, which keeps semantics
  deterministic and testable.
- **Finite by default.** Every node is created with a finite remaining
  lifetime (`Tree::with_lifetime`, `insert_child(..., lifetime)`, or
  `DEFAULT_LIFETIME = 64`). A lifetime of `0` at construction creates a
  hole directly.
- **Path resolution rule.** Every path-based operation (`get`,
  `get_mut`, `remaining`, `extend`, `insert_child`, `detach`, the
  parent resolution of `adopt`, `cursor_at`, and the internal
  `node_at` / `node_at_mut`) resolves a path the same way: walk child
  indices step by step; if the next child exists (alive or hole),
  step into it; if it does not exist and the current node is a hole,
  fail with `Error::Hole` carrying **the ancestor hole's own path**;
  if it does not exist and the current node is alive, fail with
  `Error::OutOfBounds` carrying the requested path. `OutOfBounds` is
  used only for paths that leave the structure of a living node.
- **Error precedence.** Path-resolution errors take precedence over
  `DeadNode` checks: an operation addressed below a moved-away hole
  reports that hole (`Hole`), not `DeadNode`, because resolution
  fails before any liveness check on the target runs.
- **Expiry leaves a skeleton.** When a node's remaining lifetime
  reaches zero during `advance`, that node **and all of its
  descendants** become holes (values destroyed, remaining lifetimes
  zeroed) but the child-list structure is **preserved**. Therefore
  `holes()` enumerates the destroyed descendants as well as the
  ancestor, `coverage().total` does not shrink across `advance`, and
  a descendant path reports `Hole` at its own path (resolution can
  still reach it through the skeleton).
- **Detach leaves a single childless hole.** `detach` moves the
  subtree out, so the original position keeps no children: exactly
  one hole remains there. A descendant path of a detached node
  resolves, by the rule above, to `Error::Hole` at the detach
  position.
- **Hole invariant.** If a hole has descendants (an expiry
  skeleton), they are all holes. The living-only `iter` therefore
  never needs to descend into a hole.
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
  `Error::OutOfBounds` and do not move the cursor. `Cursor::across`
  uses checked arithmetic (via `i128`): extreme deltas such as
  `isize::MAX` / `isize::MIN` fail with `OutOfBounds` and do not move
  the cursor, in both debug and release builds.
- **`Cursor::across` failures are normalized (v0.2.1).** Whatever
  the underlying reason, a failed `across` is reported as
  `Error::OutOfBounds { path: <target sibling path> }` and the
  cursor does not move. In particular, a target that resolves
  through a hole skeleton — which the path resolution rule would
  otherwise report as `Error::Hole` — is normalized to
  `OutOfBounds` at the target, so the error kind never depends on
  the direction of the move (+1 vs −1). (At the root, or when the
  target index cannot be represented, the error carries the
  cursor's current path, since no target path exists.) This
  normalization is specific to `across`; other path-based
  operations keep the path resolution rule above.
- **Detached trees restart their clock.** A tree returned by `detach`
  has `generation() == 0`; its nodes keep their remaining lifetimes.
  `adopt` preserves the subtree's remaining lifetimes unchanged.
- **`adopt` never silently loses a subtree (v0.2, breaking).**
  `adopt` returns `Result<Path, AdoptError<V>>`. `AdoptError` always
  carries the rejected subtree back to the caller
  (`AdoptError::into_subtree`). Parent-side failures are
  `AdoptError::Parent { error, subtree }`, holding the usual `Error`
  with a path into this tree; a subtree whose root is a hole is
  `AdoptError::DeadSubtree { subtree }`, which deliberately carries
  no path (a path into this tree would be meaningless for a defect
  of the subtree itself). `AdoptError` implements `Display` and
  `std::error::Error`. The crate version is 0.2.0 for this change.
  **Precedence (fixed, v0.2.1 documented):** the subtree check
  comes first — if the subtree's root is a hole, the result is
  `DeadSubtree` even when the parent side is also invalid
  (unresolvable path or hole parent); the parent is not examined
  in that case. Parent-side failures (`Parent`) are reported only
  for a living subtree. This precedence is deliberate and must not
  be reordered silently.
- **Errors are distinguished by meaning.** `Hole` (addressed a hole),
  `OutOfBounds` (addressed nothing / illegal move), `DeadNode`
  (operation requires a living node). `Error` is hand-written
  (`Display` + `std::error::Error`), zero dependencies.

## Scraping layer (v0.2)

`letless` doubles as a scraping layer over external trees such as a
DOM: an external tree is observed, ingested as a snapshot, and later
observations are audited against earlier ones.

- **`Shape<V>`** is the external form: a plain data type with
  `value: V`, `lifetime: u64` and `children: Vec<Shape<V>>`, with
  constructors `leaf` (uses `DEFAULT_LIFETIME`), `with_lifetime` and
  `node`, plus `Shape::map` (value transformation preserving
  structure and lifetimes) and `Shape::subshape(path)` (borrow the
  subshape at a path).
- **`Tree::ingest(shape)`** consumes a `Shape` and builds a `Tree`,
  preserving structure and lifetimes — the natural transformation
  from observed trees to letless trees. Naturality is stated as
  tests: detaching the subtree at `p` from `ingest(s)` equals
  `ingest(s.subshape(p))`, and `ingest` commutes with `map`
  (`ingest(s).map(f) == ingest(s.map(f))`). A shape node with
  lifetime `0` is ingested as a hole, and its whole subshape becomes
  a hole skeleton (values discarded).
- **`Tree::map(f)`** transforms values in place of a rebuild,
  preserving structure, lifetimes and the current generation; holes
  stay holes, skeleton included.
- **`Tree::audit(other)`** (requires `V: PartialEq`) is the glue
  check between two observations — e.g. one tree ingested from the
  DOM and one from rendered pixels. Both trees are walked in
  parallel by path and mismatches are reported only at the root of
  each diverging region (the inside of a subtree present on only
  one side is not enumerated): `ValueDiffers { path }` (both alive,
  values differ), `OnlyInSelf { path }` / `OnlyInOther { path }`
  (alive on one side, hole or absent on the other), and
  `StructureDiffers { path, self_children, other_children }`
  (child counts differ where both sides are alive, **or both
  sides are holes** — v0.2.1: hole skeletons are compared
  structurally too, descending into regions where both sides are
  holes, so two observations whose total node counts differ
  inside a hole skeleton are never reported clean). Extra
  children get `OnlyIn*` entries **only when the extra child is
  alive on that side** (v0.2.1); extra hole children are reported
  by `StructureDiffers` alone, since `OnlyIn*` requires "alive on
  one side" by definition. `AuditReport { compared, agreements,
  mismatches }` provides `is_clean()`.
- **Snapshot semantics.** A `Tree` obtained by `ingest` is an
  observation snapshot. Staleness of values is expressed in
  generations: as `advance` ticks, regions whose lifetime expires
  come back as holes — "a region whose observation is too old to
  trust" is exactly a hole. `audit` is then the glue verification
  between two observation channels: disagreement is reported
  explicitly at divergence roots, never silently merged.

## Deep trees

Internal traversals are iterative, with explicit stacks, rather
than recursive: `advance` (including death propagation),
`coverage` / `holes` aggregation, `ingest`, `Tree::map`,
`Tree::audit`, `Shape::map`, and the `Drop` impls of `Tree`,
`Shape` and — since v0.2.1 — `Node` itself. Putting iterative
drop on `Node` (not only on the `Tree` entry point) covers every
drop path: e.g. when a `Tree::map` closure panics on a
100,000-deep tree, unwinding drops partially built structures
and `Node`s held in locals, and those drops are iterative too,
so the panic can be caught with `catch_unwind` instead of
aborting with a stack overflow in a recursive drop. A test
covers exactly that. `unsafe` is used in `Shape::into_parts`
and `Node::into_parts` (a `ManuallyDrop` + `ptr::read`
dismantling of one node, with a SAFETY comment), needed because
`Shape` / `Node` have `Drop` impls and their fields cannot be
moved out directly.

Known limitation: `Clone` (derived) for `Tree` / `Node` / `Shape`
is still recursive, as is the derived `PartialEq` / `Debug`; cloning
or comparing a pathologically deep tree can overflow the stack.
Build and compare deep trees through `ingest` / `audit` instead.

## Future extensions

- **Gluing**: once a sharing model exists (e.g. an explicitly shared
  subtree handle), define overlap-consistency checks in mica's `glue`
  spirit — disagreement is an error carrying the conflicting paths,
  never a silent last-write-wins.
- **Natural transformations (beyond the v0.2 first step)**: `map`,
  `Shape` and `ingest` landed in v0.2 with their commutation laws
  stated as tests; richer transformations between tree shapes remain
  future work.
- **Real-time timers**: an optional mapping from generations to wall
  clock durations at the application layer. The core stays logical:
  real time would be an adapter that calls `advance`, not a change to
  node semantics, so determinism of the core is preserved.
