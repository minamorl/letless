# All objects as a tree, with self-destruct in the set — Design Notes

Status: design + first implementation slice (`src/obj.rs`, branch
`feat/all-objects-tree`). Builds on `DESIGN.md` (v0–v0.2.1); this
document covers only what is new.

## Motivation

`letless` v0.2.1 already gives one kind of value — the payload of a
`Tree<V>` — a nameless tree form with moves, finite lifetimes, holes
and coverage. The next step generalises the stance:

1. **Every Rust object is a tree node.** Not just values that happen
   to live in a `Tree`: any `T` can be placed as a node, addressed by
   `Path`, moved by reparenting, and observed through coverage.
2. **Self-destruct is part of the set.** A node is not a value plus
   an optional lifetime policy. A node *is* the triple
   `(value, lifetime, self-destruct)`. An object that carries no
   self-destruct discipline does not enter the tree — there is no
   constructor that admits it.

## Where v0.2.1 stands (audit summary)

Structurally, self-destruct is already inside every `Node`: the node
struct is `{ value: Option<V>, remaining: u64, children }`, and every
constructor assigns a finite `remaining` (`DEFAULT_LIFETIME = 64`
when not given). There is no immortal node *value*.

But the discipline is optional in three ways that matter:

- **The clock is external.** Nothing dies unless the caller remembers
  to call `Tree::advance`. A tree that is never ticked is effectively
  immortal, and the type system does not object.
- **Extension is unbounded.** `extend` uses saturating addition with
  no cap, no budget and no record. Any holder of a `&mut Tree` can
  keep any node alive forever by extending it every tick; the
  creator of the node has no way to say "this far and no further".
- **Death is silent.** Expiry zeroes the value in place. There is no
  per-node destruction behaviour, no deadline distinct from the
  remaining lifetime, and no account of what was lost — `holes()` and
  `coverage()` report the *shape* of the loss after the fact, but the
  node itself carried no terms of its own destruction.

The slice below attacks the second and third points directly (a hard
per-node deadline, set at birth, that `extend` cannot cross) and
names the first as an explicit open question rather than pretending
to solve it.

## The universal node

`obj::ObjTree<T>` wraps `Tree<Obj<T>>`, where

```rust
pub struct Obj<T> {
    value: T,
    doom: Option<u64>,   // absolute generation deadline; Some for
                         // every node born through ObjTree
}
```

`ObjTree` is a **closed world**: the only ways to create or grow one
are its own constructors (`new`, `with_doom`, `insert_child`,
`insert_child_with_doom`, `adopt`). Every one of them attaches a
`doom` to the node it creates. There is no `From<Tree<T>>`, no
default constructor, and no public field access that could admit a
bare `T`. The type is the gate: if a value is in an `ObjTree`, it
carries its self-destruct terms with it — including across `detach`
and `adopt`, because the `doom` travels inside the payload.

`ObjTree::map` maps the value and carries `doom` over unchanged, so
transformation cannot launder a node's terms away either.

## The self-destruct contract

Each node carries two clocks:

- **`remaining`** (the existing lifetime): ticks down with
  `advance`, reaches zero → the node dies. This is the *soft* clock:
  holders may prolong it with `extend`.
- **`doom`**: an absolute deadline on the tree's generation axis,
  fixed at birth by the node's creator. When `generation` reaches
  `doom`, the node dies **even if `remaining` is still positive**.
  No API moves a `doom`. `extend` is rejected with
  `ObjError::ExtendBeyondDoom` if it would push `remaining` past
  `doom - generation`.

The gap `doom - (birth_generation + lifetime)` is the node's
**headroom**: how much extension its creator grants its holders.
`ObjTree::new(v, lifetime)` grants zero headroom
(`doom = birth + lifetime`): a strict node that no holder can
prolong. `with_doom` / `insert_child_with_doom` grant explicit
headroom. A node whose `doom` is not in the future at birth is
rejected (`ObjError::DoomNotInFuture`): a living node always
satisfies `generation < doom`.

Death semantics are inherited unchanged from v0.2.x:

- Death by either clock kills the node **and all of its
  descendants** (a child's later `doom` does not save it from its
  parent's death — position in the tree is part of an object's
  terms, see below), values are destroyed, and the child structure
  remains as a **skeleton of holes**.
- `coverage().total` never shrinks across `advance`; `holes()`
  enumerates every destroyed descendant.
- Holes are never revived; `extend` on a hole is `DeadNode`, as
  before.

### Doom across clocks (detach / adopt)

Within one tree, `remaining` and `doom` tick at the same rate, so
`doom` bites only where headroom was deliberately *not* granted to
cover the full `remaining` (`doom < birth + lifetime` is allowed and
means "hard stop before the soft clock runs out").

`doom` earns its keep at tree boundaries. `detach` resets the
detached tree's generation to 0 (v0.2 semantics) while `remaining`
values are preserved — so absolute deadlines must be **re-based**:
`detach` subtracts the source tree's generation from every `doom`
in the detached subtree, and `adopt` adds the adopting tree's
current generation. Deadlines are therefore statements about a
node's own clock, not about whichever tree it currently sits in,
and a node's terms survive reparenting intact.

## Ownership as tree position

Rust's ownership maps onto the tree without new machinery:

- **Move = reparenting.** `detach` + `adopt` is the tree form of a
  move: the subtree leaves a hole at its old position (the moved-from
  place is explicit, like a moved-from binding — except the language
  lets you keep addressing it and get `Hole` instead of a
  use-after-move error at some later, unrelated site).
- **Borrowing = `Path` + `Cursor`.** A `Path` is a non-owning
  structural address; it can dangle, but dangling is *checkable* —
  resolution reports `Hole` / `OutOfBounds` instead of UB.
- **Drop = expiry.** Rust's `Drop` is the one self-destruct the
  language already mandates. `ObjTree` adds the *scheduled* form:
  destruction at a generation, not only at scope exit. A living node
  dropped with the tree is a discipline leak; `ObjTree::leak_paths()`
  lists living nodes so a holder can audit before dropping (the
  slice reports leaks; making them unrepresentable is future work).

## Invariants carried over (v0.2.x laws, restated for `ObjTree`)

1. Expiry (either clock) leaves a skeleton; descendants of a hole
   are holes; `coverage().total` is invariant under `advance`.
2. `holes()` after a death enumerates the whole destroyed subtree.
3. `audit` / `map` / `ingest` laws are untouched — `ObjTree` is a
   layer over `Tree`, not a fork of it; `into_inner` exposes the
   underlying `Tree<Obj<T>>` for the scraping layer.
4. No silent loss: `adopt` failures return the subtree
   (`ObjAdoptError` mirrors `AdoptError`, including the
   dead-subtree-first precedence).

## Out of scope for this slice

- **Wall-clock time.** Generations remain the only clock (DESIGN.md
  already defers real-time adapters; unchanged).
- **Per-node destructors / `on_expire` hooks.** Death stays silent
  in this slice; hooks raise re-entrancy questions (a hook that
  inserts children into a tree mid-`advance`) that deserve their own
  design.
- **The external clock problem.** `advance` is still caller-driven.
  Making the clock internal (a driver thread, an RAII ticker) is an
  application-layer concern; the design records it as the known
  remaining hole in "self-destruct is not optional".
- **Sharing / aliasing.** Still none: a value lives at exactly one
  path. Sheaf-style gluing remains deferred for the reasons in
  DESIGN.md.
- **`Clone` / `PartialEq` / `Debug` depth.** Inherited limitation of
  the underlying `Tree` (derived, recursive); unchanged.

## Open questions

- Should `leak_paths` become a hard guarantee — e.g. an
  `ObjTree::dismantle` that must be called, with `Drop` panicking
  (debug-only?) on living nodes — or is audit-before-drop the right
  level of force?
- Should `extend` consume from a per-node *budget* recorded at
  birth (headroom as a depletable allowance) rather than a fixed
  deadline, so extensions are accounted, not just capped?
- Is `doom` per node the right granularity, or should a subtree be
  able to inherit a deadline from its parent at insert time
  (`insert_child_inheriting_doom`)?
