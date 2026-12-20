//! Universal object nodes: any Rust value as a tree node whose
//! self-destruct discipline is part of the node itself.
//!
//! See `docs/all-objects-tree.md` for the full design. In short:
//!
//! - [`ObjTree<T>`] places an arbitrary `T` into the nameless-tree
//!   world of [`Tree`]: addressed by [`Path`], moved by
//!   detach/adopt (reparenting), reported by `holes` / `coverage`.
//! - A node is the triple `(value, remaining lifetime, doom)`. The
//!   `doom` is an absolute deadline on the generation axis, fixed at
//!   birth by the node's creator. When the tree's generation reaches
//!   a node's `doom`, the node dies **even if its remaining lifetime
//!   has not run out**, and [`ObjTree::extend`] can never push a
//!   lifetime past its `doom`. There is no constructor that admits a
//!   value without these terms: the type is the gate.
//! - `doom` is re-based at tree boundaries: `detach` subtracts the
//!   source tree's generation, `adopt` adds the adopting tree's
//!   generation, so a node's terms survive reparenting intact.

use std::fmt;

use crate::{AdoptError, Coverage, Error, Node, Path, Tree, DEFAULT_LIFETIME};

/// A value together with its self-destruct terms: the payload of
/// every node in an [`ObjTree`].
///
/// `doom` is `Some` for every node born through `ObjTree` (the only
/// way to build one). The `Option` exists so the payload type stays
/// honest about the underlying [`Tree`] being generic; `ObjTree`
/// treats a `None` doom (unreachable through its own API) as "no
/// hard deadline" defensively rather than panicking.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Obj<T> {
    value: T,
    doom: Option<u64>,
}

impl<T> Obj<T> {
    /// The wrapped value.
    pub fn value(&self) -> &T {
        &self.value
    }

    /// The absolute generation deadline of this node, if it has one.
    pub fn doom(&self) -> Option<u64> {
        self.doom
    }
}

/// Errors of the [`ObjTree`] layer: the core [`Error`] plus the
/// contract violations that only exist once self-destruct is part of
/// the node.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ObjError {
    /// A core tree error (path resolution, hole, dead node).
    Core(Error),
    /// A node was about to be created whose doom is not in the
    /// future: a living node must satisfy `generation < doom`.
    DoomNotInFuture {
        /// The requested deadline.
        deadline: u64,
        /// The tree's generation at the time of the attempt.
        generation: u64,
    },
    /// An `extend` would push the node's remaining lifetime past
    /// its doom. Extension is capped by the deadline the creator
    /// set at birth; no API moves a doom.
    ExtendBeyondDoom {
        /// The node that was to be extended.
        path: Path,
        /// Its absolute deadline.
        deadline: u64,
    },
}

impl From<Error> for ObjError {
    fn from(error: Error) -> Self {
        ObjError::Core(error)
    }
}

impl fmt::Display for ObjError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ObjError::Core(error) => write!(f, "{error}"),
            ObjError::DoomNotInFuture {
                deadline,
                generation,
            } => write!(
                f,
                "doom {deadline} is not in the future at generation {generation}"
            ),
            ObjError::ExtendBeyondDoom { path, deadline } => write!(
                f,
                "extend at {path} would cross its doom at generation {deadline}"
            ),
        }
    }
}

impl std::error::Error for ObjError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            ObjError::Core(error) => Some(error),
            _ => None,
        }
    }
}

/// Convenience result alias for the [`ObjTree`] layer.
pub type ObjResult<T> = std::result::Result<T, ObjError>;

/// Error returned by [`ObjTree::adopt`]: mirrors [`AdoptError`],
/// including its guarantee that the rejected subtree is always
/// handed back to the caller, never silently dropped.
#[derive(Debug)]
pub enum ObjAdoptError<T> {
    /// The parent could not accept the subtree.
    Parent {
        /// Why the parent rejected the adoption.
        error: Error,
        /// The subtree, returned intact.
        subtree: ObjTree<T>,
    },
    /// The subtree root is a hole; a hole cannot be adopted.
    DeadSubtree {
        /// The subtree, returned intact.
        subtree: ObjTree<T>,
    },
}

impl<T> ObjAdoptError<T> {
    /// Recovers the rejected subtree.
    pub fn into_subtree(self) -> ObjTree<T> {
        match self {
            ObjAdoptError::Parent { subtree, .. } => subtree,
            ObjAdoptError::DeadSubtree { subtree } => subtree,
        }
    }

    /// The parent-side [`Error`], if this was a parent failure.
    pub fn error(&self) -> Option<&Error> {
        match self {
            ObjAdoptError::Parent { error, .. } => Some(error),
            ObjAdoptError::DeadSubtree { .. } => None,
        }
    }

    /// Whether the failure was that the subtree root is a hole.
    pub fn is_dead_subtree(&self) -> bool {
        matches!(self, ObjAdoptError::DeadSubtree { .. })
    }
}

impl<T> fmt::Display for ObjAdoptError<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ObjAdoptError::Parent { error, .. } => write!(f, "adopt failed: {error}"),
            ObjAdoptError::DeadSubtree { .. } => {
                write!(f, "adopt failed: subtree root is a hole")
            }
        }
    }
}

impl<T: fmt::Debug> std::error::Error for ObjAdoptError<T> {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            ObjAdoptError::Parent { error, .. } => Some(error),
            ObjAdoptError::DeadSubtree { .. } => None,
        }
    }
}

/// A tree in which **every** node is an arbitrary Rust object
/// carrying its own self-destruct terms. See the module docs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ObjTree<T> {
    inner: Tree<Obj<T>>,
}

impl<T> ObjTree<T> {
    /// Creates a single-node tree. The node's doom is exactly
    /// `lifetime` generations from now: zero headroom, so no holder
    /// can extend this node at all. Use
    /// [`ObjTree::with_doom`] to grant extension headroom.
    pub fn new(value: T, lifetime: u64) -> Self {
        Self::with_doom(value, lifetime, lifetime)
            .expect("doom == lifetime is in the future whenever lifetime > 0")
    }

    /// Creates a single-node tree with an explicit doom (an absolute
    /// deadline, in generations from generation 0).
    ///
    /// # Errors
    /// [`ObjError::DoomNotInFuture`] if `lifetime > 0` and
    /// `doom == 0`: a living node must be born before its deadline.
    /// (A `lifetime` of 0 creates a hole root, as in [`Tree`], and
    /// the doom is then moot.)
    pub fn with_doom(value: T, lifetime: u64, doom: u64) -> ObjResult<Self> {
        if lifetime > 0 && doom == 0 {
            return Err(ObjError::DoomNotInFuture {
                deadline: doom,
                generation: 0,
            });
        }
        Ok(Self {
            inner: Tree::with_lifetime(
                Obj {
                    value,
                    doom: Some(doom),
                },
                lifetime,
            ),
        })
    }

    /// Creates a tree that is a single hole.
    pub fn hole() -> Self {
        Self {
            inner: Tree::hole(),
        }
    }

    /// The underlying core tree (scraping layer, `audit`, `Cursor`,
    /// and other `Tree` machinery operate on this).
    pub fn inner(&self) -> &Tree<Obj<T>> {
        &self.inner
    }

    /// Consumes this tree and returns the underlying core tree.
    pub fn into_inner(self) -> Tree<Obj<T>> {
        self.inner
    }

    /// Current logical time of this tree.
    pub fn generation(&self) -> u64 {
        self.inner.generation()
    }

    /// Returns the value at `path`. Same error rules as [`Tree::get`].
    pub fn get(&self, path: &Path) -> Result<&T, Error> {
        self.inner.get(path).map(|obj| obj.value())
    }

    /// The doom (absolute generation deadline) of the living node at
    /// `path`. Same error rules as [`Tree::get`].
    pub fn doom(&self, path: &Path) -> Result<Option<u64>, Error> {
        self.inner.get(path).map(|obj| obj.doom())
    }

    /// Remaining lifetime of the node at `path`; see
    /// [`Tree::remaining`].
    pub fn remaining(&self, path: &Path) -> Result<u64, Error> {
        self.inner.remaining(path)
    }

    /// Whether the node at `path` exists and is alive.
    pub fn is_alive(&self, path: &Path) -> bool {
        self.inner.is_alive(path)
    }

    /// Whether the node at `path` exists and is a hole.
    pub fn is_hole(&self, path: &Path) -> bool {
        self.inner.is_hole(path)
    }

    /// Paths of all holes, depth-first. See [`Tree::holes`].
    pub fn holes(&self) -> Vec<Path> {
        self.inner.holes()
    }

    /// Coverage report. See [`Tree::coverage`].
    pub fn coverage(&self) -> Coverage {
        self.inner.coverage()
    }

    /// Inserts a child whose doom is exactly `lifetime` generations
    /// from now (zero extension headroom). See
    /// [`ObjTree::insert_child_with_doom`] for the general form.
    pub fn insert_child(&mut self, parent: &Path, value: T, lifetime: u64) -> ObjResult<Path> {
        let doom = self.generation().saturating_add(lifetime);
        self.insert_child_with_doom(parent, value, lifetime, doom)
    }

    /// Inserts a child with [`DEFAULT_LIFETIME`] and zero headroom.
    pub fn insert_child_default(&mut self, parent: &Path, value: T) -> ObjResult<Path> {
        self.insert_child(parent, value, DEFAULT_LIFETIME)
    }

    /// Inserts a new living child under the living node at `parent`,
    /// with an explicit absolute `doom` deadline.
    ///
    /// `doom` may be earlier than `generation + lifetime` (a hard
    /// stop before the soft clock runs out) or later (headroom that
    /// holders may spend via [`ObjTree::extend`]), but for a living
    /// child it must lie in the future.
    ///
    /// # Errors
    /// [`ObjError::DoomNotInFuture`] if `lifetime > 0` and
    /// `doom <= generation`; otherwise the core [`Error`] rules of
    /// [`Tree::insert_child`] apply (returned as [`ObjError::Core`]).
    pub fn insert_child_with_doom(
        &mut self,
        parent: &Path,
        value: T,
        lifetime: u64,
        doom: u64,
    ) -> ObjResult<Path> {
        if lifetime > 0 && doom <= self.generation() {
            return Err(ObjError::DoomNotInFuture {
                deadline: doom,
                generation: self.generation(),
            });
        }
        let obj = Obj {
            value,
            doom: Some(doom),
        };
        Ok(self.inner.insert_child(parent, obj, lifetime)?)
    }

    /// Advances logical time. Nodes die when their remaining
    /// lifetime runs out (core rule) **or** when the generation
    /// reaches their doom, whichever comes first; either death takes
    /// the whole subtree down as a hole skeleton, and
    /// `coverage().total` is unchanged.
    pub fn advance(&mut self, generations: u64) {
        self.inner.advance(generations);
        let now = self.inner.generation();
        enforce_doom(self.inner.root_mut(), now);
    }

    /// Extends the remaining lifetime of the living node at `path`,
    /// capped by its doom: the extension is rejected if it would
    /// push the remaining lifetime past `doom - generation`.
    ///
    /// # Errors
    /// [`ObjError::ExtendBeyondDoom`] if the cap would be crossed;
    /// otherwise the core [`Error`] rules of [`Tree::extend`] apply
    /// (returned as [`ObjError::Core`]).
    pub fn extend(&mut self, path: &Path, extra: u64) -> ObjResult<()> {
        // Resolve first so error kinds match Tree::extend exactly
        // (DeadNode for holes, OutOfBounds for missing paths).
        let remaining = self.inner.remaining(path)?;
        let obj = self.inner.get(path).expect("node resolved alive above");
        if let Some(deadline) = obj.doom() {
            let allowed = deadline.saturating_sub(self.generation());
            if remaining.saturating_add(extra) > allowed {
                return Err(ObjError::ExtendBeyondDoom {
                    path: path.clone(),
                    deadline,
                });
            }
        }
        self.inner.extend(path, extra)?;
        Ok(())
    }

    /// Cuts the subtree at `path` out as an independent `ObjTree`
    /// (generation restarts at 0, as in [`Tree::detach`]). Every
    /// doom in the detached subtree is re-based by subtracting this
    /// tree's current generation, so deadlines stay relative to the
    /// subtree's own clock.
    ///
    /// # Errors
    /// The core [`Error`] rules of [`Tree::detach`] apply.
    pub fn detach(&mut self, path: &Path) -> Result<ObjTree<T>, Error> {
        let base = self.generation();
        let detached = self.inner.detach(path)?;
        Ok(ObjTree {
            inner: detached.map(|obj| Obj {
                value: obj.value,
                doom: obj.doom.map(|d| d.saturating_sub(base)),
            }),
        })
    }

    /// Attaches `subtree` under the living node at `parent`. Every
    /// doom in the subtree is re-based by adding this tree's current
    /// generation, so the subtree's deadlines are preserved relative
    /// to its own clock.
    ///
    /// # Errors
    /// Mirrors [`Tree::adopt`], including the dead-subtree-first
    /// precedence; the subtree is always returned inside
    /// [`ObjAdoptError`] on failure.
    pub fn adopt(
        &mut self,
        parent: &Path,
        subtree: ObjTree<T>,
    ) -> std::result::Result<Path, ObjAdoptError<T>> {
        let base = self.generation();
        let shifted = ObjTree {
            inner: subtree.inner.map(|obj| Obj {
                value: obj.value,
                doom: obj.doom.map(|d| d.saturating_add(base)),
            }),
        };
        match self.inner.adopt(parent, shifted.inner) {
            Ok(path) => Ok(path),
            Err(AdoptError::Parent { error, subtree }) => Err(ObjAdoptError::Parent {
                error,
                subtree: ObjTree { inner: subtree },
            }),
            Err(AdoptError::DeadSubtree { subtree }) => Err(ObjAdoptError::DeadSubtree {
                subtree: ObjTree { inner: subtree },
            }),
        }
    }

    /// Maps every living value, preserving structure, lifetimes,
    /// generation — and each node's doom. Transformation cannot
    /// launder a node's self-destruct terms away.
    pub fn map<W>(self, mut f: impl FnMut(T) -> W) -> ObjTree<W> {
        ObjTree {
            inner: self.inner.map(|obj| Obj {
                value: f(obj.value),
                doom: obj.doom,
            }),
        }
    }

    /// Paths of all living nodes, depth-first. Dropping an
    /// `ObjTree` while this list is non-empty destroys living
    /// objects outside the discipline of `advance` — a leak by the
    /// terms of the design (see `docs/all-objects-tree.md`). Audit
    /// with this before dropping; an empty list means every object
    /// died by its own terms (or was detached/adopted away).
    pub fn leak_paths(&self) -> Vec<Path> {
        let mut out = Vec::new();
        let mut stack: Vec<(Path, &Node<Obj<T>>)> = vec![(Path::root(), self.inner.root_node())];
        while let Some((path, node)) = stack.pop() {
            if node.is_alive() {
                out.push(path.clone());
            }
            for (index, child) in node.children().iter().enumerate().rev() {
                stack.push((path.child(index), child));
            }
        }
        out
    }
}

/// Kills every living node whose doom has been reached, subtree and
/// all. Runs after the core `advance`, so it only sees nodes whose
/// remaining lifetime has *not* run out — exactly the nodes the hard
/// deadline exists for. Iterative (explicit stack).
fn enforce_doom<T>(root: &mut Node<Obj<T>>, generation: u64) {
    let mut stack: Vec<&mut Node<Obj<T>>> = vec![root];
    while let Some(node) = stack.pop() {
        if !node.is_alive() {
            // Invariant: descendants of a hole are holes already.
            continue;
        }
        let doomed = node
            .value()
            .and_then(|obj| obj.doom())
            .map(|deadline| deadline <= generation)
            .unwrap_or(false);
        if doomed {
            node.kill_subtree();
            continue;
        }
        for child in node.children_mut().iter_mut().rev() {
            stack.push(child);
        }
    }
}
