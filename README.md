# letless

Zero-dependency **nameless trees with moves, finite lifetimes, holes and coverage** in **Rust**.

Instead of naming nodes with `let`-bindings (which silently go stale, alias each other, and leave dangling references when a value moves or dies), `letless` addresses every node by a structural `Path` — a sequence of child indices from the root. A subtree is a complete value on its own: it can be detached, moved, and adopted elsewhere, and the place it left becomes an explicit **hole** rather than a silent gap.

`letless` is the grammar counterpart of [`mica`](https://github.com/minamorl/mica): where mica treats local objects as vector-valued sheaf sections over `[0, 1]^n` and reports missing regions explicitly via `coverage_gaps`, letless treats a tree as the object and reports its missing parts explicitly via `holes()` / `coverage()`.

## Why nameless trees?

1. **Moves leave holes (`detach` / `adopt`)** — `detach(path)` cuts a subtree out as an independent `Tree` and leaves a hole at the original position; sibling indices do not shift, so existing `Path`s stay meaningful. `adopt(parent, subtree)` attaches a subtree under a living node. Adopting into a hole is an error.
2. **Finite lifetimes (self-destruct timers)** — Logical time is counted in generations. Every node is born with a finite remaining lifetime; `advance(n)` ticks the whole tree, and a node whose lifetime reaches zero is destroyed together with all of its descendants, leaving a hole. The only way to prolong a life is the explicit `extend(path, extra)`; a hole can never be revived.
3. **Holes and coverage (`holes` / `coverage`)** — `get(path)` distinguishes a hole (`Error::Hole`) from a path that addresses nothing (`Error::OutOfBounds`). `coverage()` returns `(total nodes, living nodes, holes)` — the tree analogue of mica's `coverage_gaps`.
4. **Cross-dimensional traversal (`Cursor`)** — A zipper moves along the child axis (`descend` / `ascend`), the sibling axis (`across`), and back to the root (`to_root`). Combined with `advance`, traversal also runs along the generation axis: where a cursor is in the tree, and when in its lifetime, are independent coordinates.

## Quick Example

```rust
use letless::{Path, Tree};

let mut tree = Tree::with_lifetime("root", 10);
let child = tree.insert_child(&Path::root(), "child", 2).unwrap();
assert_eq!(tree.get(&child).unwrap(), &"child");

// Two generations pass: the child dies and becomes a hole.
tree.advance(2);
assert!(tree.get(&child).is_err());
assert_eq!(tree.holes(), vec![child.clone()]);

// Move the root's other subtree out; the old position becomes a hole.
let other = tree.insert_child(&Path::root(), "other", 10).unwrap();
let detached = tree.detach(&other).unwrap();
assert_eq!(detached.get(&Path::root()).unwrap(), &"other");
assert!(tree.is_hole(&other));

// Coverage reports the damage explicitly.
let cov = tree.coverage();
assert_eq!(cov.alive + cov.hole_count(), cov.total);
```

## Core API

| Type | Primitives | Role |
| --- | --- | --- |
| `Path` | `root`, `from_slice`, `child`, `parent`, `indices` | Structural node address (child indices only; no names) |
| `Tree<V>` | `new`, `with_lifetime`, `insert_child`, `get`, `advance`, `extend`, `detach`, `adopt`, `holes`, `coverage`, `iter`, `iter_holes`, `cursor` | Nameless tree with lifetimes, moves, holes and coverage |
| `Node<V>` | `is_alive`, `value`, `remaining`, `children` | One node: optional value, remaining lifetime, children |
| `Cursor<'a, V>` | `descend`, `ascend`, `across`, `to_root`, `get` | Zipper traversal along child / sibling / root axes |
| `Coverage` | `total`, `alive`, `holes`, `hole_count`, `alive_ratio` | Total / living / hole enumeration (mica `coverage_gaps` analogue) |
| `Error` | `Hole`, `OutOfBounds`, `DeadNode` | Hand-written error type, distinguished by meaning |

## Running Tests

```bash
cargo test
cargo clippy --all-targets -- -D warnings
cargo fmt --check
```

See `DESIGN.md` for the mapping between the original five design elements and v0, the lifetime / hole semantics decisions, and the deferred extensions (full sheaf gluing and natural-transformation combinators).

## License

MIT
