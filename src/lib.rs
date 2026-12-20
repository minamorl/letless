//! # letless
//!
//! Zero-dependency **nameless trees with moves, finite lifetimes, holes and
//! coverage**.
//!
//! Where [`mica`](https://crates.io/crates/mica) treats local objects as
//! vector-valued sheaf sections over `[0, 1]^n` and reports missing regions
//! explicitly via `coverage_gaps`, `letless` applies the same instinct to
//! trees: nodes have no names (`let`-bindings), are addressed only by a
//! structural [`Path`], carry a finite lifetime measured in generations, and
//! when they die or are moved away they leave an explicit **hole** that
//! [`Tree::holes`] and [`Tree::coverage`] report instead of silently
//! shifting siblings or failing later.
//!
//! ## Core guarantees
//!
//! - **Namelessness**: a node is reachable only through its [`Path`] (a
//!   sequence of child indices). A detached subtree is a complete value.
//! - **Finite lifetime**: every node is born with a remaining lifetime in
//!   generations. [`Tree::advance`] ticks the whole tree; a node whose
//!   remaining lifetime reaches zero becomes a hole together with all of
//!   its descendants — values are destroyed but the structure remains as
//!   a skeleton of holes. Extension is explicit ([`Tree::extend`])
//!   and holes can never be revived.
//! - **Moves**: [`Tree::detach`] cuts a subtree out as an independent
//!   [`Tree`] and leaves a hole in its place (sibling indices do not
//!   shift); [`Tree::adopt`] attaches a subtree under a living node.
//! - **Coverage**: [`Tree::coverage`] returns total node count, living
//!   node count and the enumeration of holes — the tree analogue of
//!   mica's `coverage_gaps`.
//! - **Cross-dimensional traversal**: a [`Cursor`] zipper moves along the
//!   child axis (`descend` / `ascend`), the sibling axis (`across`) and
//!   back to the root; [`Tree::advance`] is traversal along the generation
//!   axis. See `DESIGN.md`.
//!
//! ## Example
//!
//! ```
//! use letless::{Path, Tree};
//!
//! let mut tree = Tree::with_lifetime("root", 10);
//! let child = tree
//!     .insert_child(&Path::root(), "child", 2)
//!     .unwrap();
//! assert_eq!(tree.get(&child).unwrap(), &"child");
//!
//! // Two generations pass: the child dies and becomes a hole.
//! tree.advance(2);
//! assert!(tree.get(&child).is_err());
//! assert_eq!(tree.holes(), vec![child.clone()]);
//!
//! // The root is still alive and can be extended explicitly.
//! tree.extend(&Path::root(), 5).unwrap();
//! assert_eq!(tree.remaining(&Path::root()).unwrap(), 13);
//! ```

use std::fmt;

pub mod obj;

/// Default remaining lifetime (in generations) for newly created nodes.
pub const DEFAULT_LIFETIME: u64 = 64;

/// Errors distinguished by meaning, in the style of mica's hand-written
/// error type. No external crates are used.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    /// The addressed node exists structurally but is a hole (its value was
    /// destroyed by lifetime expiry or removed by `detach`).
    Hole { path: Path },
    /// The path does not address any node (a child index is out of range,
    /// or an `ascend` / `across` move would leave the tree).
    OutOfBounds { path: Path },
    /// An operation that requires a living node (e.g. `extend`, `adopt`,
    /// `detach`) was attempted on a dead node / hole.
    DeadNode { path: Path },
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Hole { path } => write!(f, "hole at path {path}"),
            Error::OutOfBounds { path } => write!(f, "path out of bounds: {path}"),
            Error::DeadNode { path } => write!(f, "dead node at path {path}"),
        }
    }
}

impl std::error::Error for Error {}

/// Convenience result alias.
pub type Result<T> = std::result::Result<T, Error>;

/// Error returned by [`Tree::adopt`]. It **always** carries the
/// rejected subtree back to the caller, so a failed adoption never
/// silently destroys the subtree: it can be recovered with
/// [`AdoptError::into_subtree`] and retried elsewhere.
///
/// The two failure modes are deliberately distinguishable:
///
/// - [`AdoptError::Parent`] — the parent side failed. It holds the
///   usual [`Error`], with a path that addresses a node in *this*
///   tree (path resolution errors take precedence, then the
///   parent-is-a-hole `DeadNode` check).
/// - [`AdoptError::DeadSubtree`] — the subtree's own root is a hole.
///   It carries no path, because a path into this tree would be
///   meaningless for a defect of the subtree itself.
#[derive(Debug)]
pub enum AdoptError<V> {
    /// The parent could not accept the subtree.
    Parent {
        /// Why the parent rejected the adoption.
        error: Error,
        /// The subtree, returned intact.
        subtree: Tree<V>,
    },
    /// The subtree root is a hole; a hole cannot be adopted.
    DeadSubtree {
        /// The subtree, returned intact.
        subtree: Tree<V>,
    },
}

impl<V> AdoptError<V> {
    /// Recovers the rejected subtree.
    pub fn into_subtree(self) -> Tree<V> {
        match self {
            AdoptError::Parent { subtree, .. } => subtree,
            AdoptError::DeadSubtree { subtree } => subtree,
        }
    }

    /// The parent-side [`Error`], if this was a parent failure.
    pub fn error(&self) -> Option<&Error> {
        match self {
            AdoptError::Parent { error, .. } => Some(error),
            AdoptError::DeadSubtree { .. } => None,
        }
    }

    /// Whether the failure was that the subtree root is a hole.
    pub fn is_dead_subtree(&self) -> bool {
        matches!(self, AdoptError::DeadSubtree { .. })
    }
}

impl<V> fmt::Display for AdoptError<V> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            AdoptError::Parent { error, .. } => write!(f, "adopt failed: {error}"),
            AdoptError::DeadSubtree { .. } => {
                write!(f, "adopt failed: subtree root is a hole")
            }
        }
    }
}

impl<V: fmt::Debug> std::error::Error for AdoptError<V> {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            AdoptError::Parent { error, .. } => Some(error),
            AdoptError::DeadSubtree { .. } => None,
        }
    }
}

/// A structural address into a [`Tree`]: a sequence of child indices from
/// the root. The empty path addresses the root.
///
/// Paths are the *only* way to address nodes — nodes carry no names.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Default)]
pub struct Path {
    indices: Vec<usize>,
}

impl Path {
    /// The path of the root node (empty index sequence).
    pub fn root() -> Self {
        Self {
            indices: Vec::new(),
        }
    }

    /// Builds a path from a slice of child indices.
    pub fn from_slice(indices: &[usize]) -> Self {
        Self {
            indices: indices.to_vec(),
        }
    }

    /// Builds a path from an owned vector of child indices.
    pub fn new(indices: Vec<usize>) -> Self {
        Self { indices }
    }

    /// The child indices, root first.
    pub fn indices(&self) -> &[usize] {
        &self.indices
    }

    /// Depth of the addressed node (root has depth 0).
    pub fn len(&self) -> usize {
        self.indices.len()
    }

    /// Whether this is the root path.
    pub fn is_empty(&self) -> bool {
        self.indices.is_empty()
    }

    /// The path of the `index`-th child of the node at this path.
    pub fn child(&self, index: usize) -> Self {
        let mut indices = self.indices.clone();
        indices.push(index);
        Self { indices }
    }

    /// The parent path, or `None` at the root.
    pub fn parent(&self) -> Option<Self> {
        if self.indices.is_empty() {
            None
        } else {
            Some(Self {
                indices: self.indices[..self.indices.len() - 1].to_vec(),
            })
        }
    }
}

impl fmt::Display for Path {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.indices.is_empty() {
            return write!(f, "/");
        }
        for i in &self.indices {
            write!(f, "/{i}")?;
        }
        Ok(())
    }
}

/// A single node of a [`Tree`].
///
/// Internal state: an optional value (`None` means hole), a remaining
/// lifetime in generations, and the child nodes. A hole always has no
/// value and zero remaining lifetime, but it may retain child structure:
/// when a node expires, its whole subtree becomes a skeleton of holes
/// (values destroyed, structure preserved), so descendants of a hole,
/// if any, are always holes themselves. A hole created by `detach`
/// has no children, because the subtree was moved out.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Node<V> {
    value: Option<V>,
    remaining: u64,
    children: Vec<Node<V>>,
}

impl<V> Node<V> {
    fn alive(value: V, remaining: u64) -> Self {
        Self {
            value: Some(value),
            remaining,
            children: Vec::new(),
        }
    }

    fn hole() -> Self {
        Self {
            value: None,
            remaining: 0,
            children: Vec::new(),
        }
    }

    /// Whether this node is alive (has a value).
    pub fn is_alive(&self) -> bool {
        self.value.is_some()
    }

    /// The value, if alive.
    pub fn value(&self) -> Option<&V> {
        self.value.as_ref()
    }

    /// Remaining lifetime in generations (0 for holes).
    pub fn remaining(&self) -> u64 {
        self.remaining
    }

    /// The child nodes. Holes left by expiry keep their child
    /// structure (a skeleton of holes); holes left by `detach` have
    /// no children.
    pub fn children(&self) -> &[Node<V>] {
        &self.children
    }

    /// Crate-internal mutable access to the child list, for
    /// extension modules (e.g. `obj`) that enforce additional node
    /// discipline on top of the core tree.
    pub(crate) fn children_mut(&mut self) -> &mut [Node<V>] {
        &mut self.children
    }

    /// Crate-internal alias of `kill` for extension modules.
    pub(crate) fn kill_subtree(&mut self) {
        self.kill();
    }

    /// Turns this node and all of its descendants into holes,
    /// preserving the child structure. Iterative (explicit stack).
    fn kill(&mut self) {
        let mut stack: Vec<&mut Node<V>> = vec![self];
        while let Some(node) = stack.pop() {
            node.value = None;
            node.remaining = 0;
            for child in node.children.iter_mut().rev() {
                stack.push(child);
            }
        }
    }

    /// Iterative advance with an explicit stack (no recursion, so
    /// deep trees do not overflow the call stack).
    fn advance(&mut self, generations: u64) {
        if generations == 0 {
            return;
        }
        let mut stack: Vec<&mut Node<V>> = vec![self];
        while let Some(node) = stack.pop() {
            if !node.is_alive() {
                // Invariant: descendants of a hole are holes already.
                continue;
            }
            if generations >= node.remaining {
                node.kill();
                continue;
            }
            node.remaining -= generations;
            for child in node.children.iter_mut().rev() {
                stack.push(child);
            }
        }
    }

    /// Dismantles one node into its parts without recursive drop.
    /// Needed because `Node` has a `Drop` impl, so its fields cannot
    /// be moved out directly (same technique as `Shape::into_parts`).
    fn into_parts(self) -> (Option<V>, u64, Vec<Node<V>>) {
        let this = std::mem::ManuallyDrop::new(self);
        let remaining = this.remaining;
        // SAFETY: `this` is a ManuallyDrop, so the original Node is
        // never dropped. Each non-Copy field is ptr::read exactly
        // once here and ownership is transferred to the caller; the
        // fields are never used again through `this`.
        let value = unsafe { std::ptr::read(&this.value) };
        // SAFETY: same as above, for the `children` field.
        let children = unsafe { std::ptr::read(&this.children) };
        (value, remaining, children)
    }
}

/// Iterative drop for nodes: dismantle the subtree with an explicit
/// stack so dropping a very deep node does not overflow the call
/// stack. This covers *every* drop path of a `Node` — not only drops
/// that go through `Tree` (e.g. a deep subtree held in a local during
/// `Tree::map`, or the unwinding drop of partially built structures
/// after a panic in a `map` closure).
impl<V> Drop for Node<V> {
    fn drop(&mut self) {
        let mut stack: Vec<Node<V>> = std::mem::take(&mut self.children);
        while let Some(mut node) = stack.pop() {
            stack.append(&mut node.children);
            // `node` now has no children and drops shallowly.
        }
    }
}

/// Coverage report for a [`Tree`]: the tree analogue of mica's
/// `coverage_gaps`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Coverage {
    /// Total number of structural nodes, including hole placeholders.
    pub total: usize,
    /// Number of living nodes.
    pub alive: usize,
    /// Paths of all holes, in depth-first order.
    pub holes: Vec<Path>,
}

impl Coverage {
    /// Number of holes.
    pub fn hole_count(&self) -> usize {
        self.holes.len()
    }

    /// Fraction of nodes that are alive (`1.0` for an empty-of-holes tree;
    /// defined as `1.0` when `total == 0`, which cannot happen for a
    /// `Tree` since the root always exists structurally).
    pub fn alive_ratio(&self) -> f64 {
        if self.total == 0 {
            1.0
        } else {
            self.alive as f64 / self.total as f64
        }
    }
}

/// A nameless tree whose nodes have finite lifetimes.
///
/// See the crate-level documentation for the semantics of lifetimes,
/// moves, holes and coverage.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Tree<V> {
    root: Node<V>,
    generation: u64,
}

impl<V> Tree<V> {
    /// Creates a single-node tree with [`DEFAULT_LIFETIME`].
    pub fn new(value: V) -> Self {
        Self::with_lifetime(value, DEFAULT_LIFETIME)
    }

    /// Creates a single-node tree with an explicit lifetime in generations.
    ///
    /// A lifetime of `0` creates a tree whose root is already a hole.
    pub fn with_lifetime(value: V, lifetime: u64) -> Self {
        let root = if lifetime == 0 {
            Node::hole()
        } else {
            Node::alive(value, lifetime)
        };
        Self {
            root,
            generation: 0,
        }
    }

    /// Creates a tree that is a single hole (e.g. the residue of a
    /// detached root).
    pub fn hole() -> Self {
        Self {
            root: Node::hole(),
            generation: 0,
        }
    }

    /// Current logical time: total generations advanced so far.
    pub fn generation(&self) -> u64 {
        self.generation
    }

    /// The root node (structural access).
    pub fn root_node(&self) -> &Node<V> {
        &self.root
    }

    /// Crate-internal mutable access to the root node, for
    /// extension modules (e.g. `obj`).
    pub(crate) fn root_mut(&mut self) -> &mut Node<V> {
        &mut self.root
    }

    /// Path resolution rule (applies uniformly to every operation):
    /// walk child indices one step at a time. If the next child
    /// exists (alive or hole), step into it. If it does not exist
    /// and the current node is a hole, the path went below a hole
    /// whose subtree was moved away, so report that ancestor hole
    /// (`Error::Hole` with the ancestor's own path). If it does not
    /// exist and the current node is alive, the path simply leaves
    /// the structure (`Error::OutOfBounds` with the requested path).
    fn node_at(&self, path: &Path) -> Result<&Node<V>> {
        let mut node = &self.root;
        let mut prefix = Path::root();
        for &index in path.indices() {
            match node.children.get(index) {
                Some(child) => {
                    node = child;
                    prefix = prefix.child(index);
                }
                None if !node.is_alive() => {
                    return Err(Error::Hole { path: prefix });
                }
                None => {
                    return Err(Error::OutOfBounds { path: path.clone() });
                }
            }
        }
        Ok(node)
    }

    fn node_at_mut(&mut self, path: &Path) -> Result<&mut Node<V>> {
        // Resolve immutably first so the error follows the rule above
        // exactly; the mutable walk below then cannot fail.
        let _ = self.node_at(path)?;
        let mut node = &mut self.root;
        for &index in path.indices() {
            node = node
                .children
                .get_mut(index)
                .expect("path resolved by node_at above");
        }
        Ok(node)
    }

    /// Returns the value at `path`.
    ///
    /// # Errors
    /// - [`Error::Hole`] if the node is a hole.
    /// - [`Error::OutOfBounds`] if the path addresses no node.
    pub fn get(&self, path: &Path) -> Result<&V> {
        let node = self.node_at(path)?;
        node.value
            .as_ref()
            .ok_or_else(|| Error::Hole { path: path.clone() })
    }

    /// Returns a mutable reference to the value at `path`.
    pub fn get_mut(&mut self, path: &Path) -> Result<&mut V> {
        // Check bounds/aliveness immutably first for clean error kinds.
        let _ = self.get(path)?;
        let node = self.node_at_mut(path)?;
        Ok(node.value.as_mut().expect("checked alive above"))
    }

    /// Whether the node at `path` exists and is alive.
    pub fn is_alive(&self, path: &Path) -> bool {
        matches!(self.node_at(path), Ok(node) if node.is_alive())
    }

    /// Whether the node at `path` exists and is a hole.
    pub fn is_hole(&self, path: &Path) -> bool {
        matches!(self.node_at(path), Ok(node) if !node.is_alive())
    }

    /// Remaining lifetime of the node at `path`.
    ///
    /// # Errors
    /// [`Error::DeadNode`] for holes, [`Error::OutOfBounds`] for missing paths.
    pub fn remaining(&self, path: &Path) -> Result<u64> {
        let node = self.node_at(path)?;
        if node.is_alive() {
            Ok(node.remaining)
        } else {
            Err(Error::DeadNode { path: path.clone() })
        }
    }

    /// Inserts a new living child under the living node at `parent` and
    /// returns the child's path.
    ///
    /// # Errors
    /// [`Error::DeadNode`] if the parent is a hole,
    /// [`Error::OutOfBounds`] if the parent path addresses no node.
    /// A `lifetime` of 0 inserts a hole placeholder.
    pub fn insert_child(&mut self, parent: &Path, value: V, lifetime: u64) -> Result<Path> {
        let parent_node = self.node_at(parent)?;
        if !parent_node.is_alive() {
            return Err(Error::DeadNode {
                path: parent.clone(),
            });
        }
        let index = parent_node.children.len();
        let node = self.node_at_mut(parent)?;
        if lifetime == 0 {
            node.children.push(Node::hole());
        } else {
            node.children.push(Node::alive(value, lifetime));
        }
        Ok(parent.child(index))
    }

    /// Inserts a child with [`DEFAULT_LIFETIME`]; see [`Tree::insert_child`].
    pub fn insert_child_default(&mut self, parent: &Path, value: V) -> Result<Path> {
        self.insert_child(parent, value, DEFAULT_LIFETIME)
    }

    /// Advances logical time by `generations` for the whole tree.
    ///
    /// Each living node's remaining lifetime decreases by `generations`;
    /// a node whose remaining lifetime reaches zero becomes a hole, and
    /// all of its descendants become holes with it (values destroyed,
    /// structure preserved as a skeleton; `coverage().total` is
    /// unchanged).
    pub fn advance(&mut self, generations: u64) {
        self.generation = self.generation.saturating_add(generations);
        self.root.advance(generations);
    }

    /// Explicitly extends the lifetime of the living node at `path` by
    /// `extra` generations. This is the only way to prolong a life.
    ///
    /// # Errors
    /// [`Error::DeadNode`] if the node is already a hole (holes cannot be
    /// revived), [`Error::OutOfBounds`] if the path addresses no node.
    pub fn extend(&mut self, path: &Path, extra: u64) -> Result<()> {
        let node = self.node_at(path)?;
        if !node.is_alive() {
            return Err(Error::DeadNode { path: path.clone() });
        }
        let node = self.node_at_mut(path)?;
        node.remaining = node.remaining.saturating_add(extra);
        Ok(())
    }

    /// Cuts the subtree at `path` out of this tree and returns it as an
    /// independent [`Tree`]. The original position becomes a hole;
    /// sibling indices do not shift.
    ///
    /// # Errors
    /// [`Error::DeadNode`] if the subtree root is a hole,
    /// [`Error::OutOfBounds`] if the path addresses no node.
    pub fn detach(&mut self, path: &Path) -> Result<Tree<V>> {
        let node = self.node_at(path)?;
        if !node.is_alive() {
            return Err(Error::DeadNode { path: path.clone() });
        }
        let taken = {
            let node = self.node_at_mut(path)?;
            std::mem::replace(node, Node::hole())
        };
        Ok(Tree {
            root: taken,
            generation: 0,
        })
    }

    /// Attaches `subtree` as a new child of the living node at `parent`
    /// and returns the attached subtree root's new path.
    ///
    /// # Errors
    /// On any failure the subtree is returned to the caller inside
    /// [`AdoptError`] (never silently dropped). Parent-side failures
    /// are [`AdoptError::Parent`] holding the usual [`Error`] (path
    /// resolution first, then `DeadNode` if the parent is a hole);
    /// a subtree whose root is a hole is [`AdoptError::DeadSubtree`],
    /// which carries no path into this tree.
    ///
    /// Precedence (fixed, by design): the subtree check comes
    /// *first*. If the subtree's root is a hole, the result is
    /// [`AdoptError::DeadSubtree`] even when the parent side is also
    /// invalid (unresolvable path or hole parent) — the parent is
    /// not examined at all in that case. Only for a living subtree
    /// are parent-side failures reported as [`AdoptError::Parent`].
    pub fn adopt(
        &mut self,
        parent: &Path,
        mut subtree: Tree<V>,
    ) -> std::result::Result<Path, AdoptError<V>> {
        if !subtree.root.is_alive() {
            return Err(AdoptError::DeadSubtree { subtree });
        }
        let parent_node = match self.node_at(parent) {
            Ok(node) => node,
            Err(error) => return Err(AdoptError::Parent { error, subtree }),
        };
        if !parent_node.is_alive() {
            return Err(AdoptError::Parent {
                error: Error::DeadNode {
                    path: parent.clone(),
                },
                subtree,
            });
        }
        let index = parent_node.children.len();
        let node = self.node_at_mut(parent).expect("parent resolved above");
        node.children
            .push(std::mem::replace(&mut subtree.root, Node::hole()));
        Ok(parent.child(index))
    }

    /// Paths of all holes, in depth-first (pre-order) order.
    pub fn holes(&self) -> Vec<Path> {
        let mut out = Vec::new();
        collect_holes(&self.root, &Path::root(), &mut out);
        out
    }

    /// Coverage report: `(total nodes, living nodes, holes)`.
    pub fn coverage(&self) -> Coverage {
        let mut total = 0usize;
        let mut alive = 0usize;
        count_nodes(&self.root, &mut total, &mut alive);
        Coverage {
            total,
            alive,
            holes: self.holes(),
        }
    }

    /// Total number of structural nodes, including holes.
    pub fn total_nodes(&self) -> usize {
        self.coverage().total
    }

    /// Number of living nodes.
    pub fn alive_count(&self) -> usize {
        self.coverage().alive
    }

    /// Depth-first (pre-order) iterator over living nodes only, yielding
    /// `(Path, &V)`. Holes are never yielded.
    pub fn iter(&self) -> Iter<'_, V> {
        Iter {
            stack: vec![(Path::root(), &self.root)],
        }
    }

    /// Depth-first iterator over hole paths only.
    pub fn iter_holes(&self) -> HoleIter<'_, V> {
        HoleIter {
            stack: vec![(Path::root(), &self.root)],
        }
    }

    /// A [`Cursor`] (zipper) positioned at the root of this tree.
    pub fn cursor(&self) -> Cursor<'_, V> {
        Cursor {
            tree: self,
            path: Path::root(),
        }
    }

    /// A [`Cursor`] positioned at `path`, if that path addresses a node
    /// (alive or hole).
    pub fn cursor_at(&self, path: &Path) -> Result<Cursor<'_, V>> {
        let _ = self.node_at(path)?;
        Ok(Cursor {
            tree: self,
            path: path.clone(),
        })
    }
}

// ---------------------------------------------------------------------
// Scraping layer: Shape (external tree form), ingest (natural
// transformation into Tree), Tree::map, and Tree::audit (glue check
// between two observations). See DESIGN.md, "Scraping layer".
// ---------------------------------------------------------------------

/// The shape of an external tree (e.g. an observed DOM) before it is
/// ingested into a [`Tree`]. A plain data type: a value, a lifetime
/// in generations, and child shapes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Shape<V> {
    /// The observed value at this node.
    pub value: V,
    /// Lifetime in generations to give the ingested node.
    /// `0` ingests as a hole (and the whole subshape as a hole
    /// skeleton; values are discarded).
    pub lifetime: u64,
    /// Child shapes, in order.
    pub children: Vec<Shape<V>>,
}

impl<V> Shape<V> {
    /// A leaf shape with [`DEFAULT_LIFETIME`].
    pub fn leaf(value: V) -> Self {
        Self::with_lifetime(value, DEFAULT_LIFETIME)
    }

    /// A leaf shape with an explicit lifetime.
    pub fn with_lifetime(value: V, lifetime: u64) -> Self {
        Self {
            value,
            lifetime,
            children: Vec::new(),
        }
    }

    /// A shape with children and an explicit lifetime.
    pub fn node(value: V, lifetime: u64, children: Vec<Shape<V>>) -> Self {
        Self {
            value,
            lifetime,
            children,
        }
    }

    /// Dismantles one shape node into its parts without recursive drop.
    fn into_parts(self) -> (V, u64, Vec<Shape<V>>) {
        let this = std::mem::ManuallyDrop::new(self);
        let lifetime = this.lifetime;
        // SAFETY: `this` is a ManuallyDrop, so the original Shape is
        // never dropped. Each non-Copy field is ptr::read exactly
        // once here and ownership is transferred to the caller; the
        // fields are never used again through `this`.
        let value = unsafe { std::ptr::read(&this.value) };
        // SAFETY: same as above, for the `children` field.
        let children = unsafe { std::ptr::read(&this.children) };
        (value, lifetime, children)
    }

    /// Maps every value, preserving structure and lifetimes.
    /// Iterative (explicit stack), so deep shapes are safe.
    pub fn map<W>(self, mut f: impl FnMut(V) -> W) -> Shape<W> {
        struct Frame<V, W> {
            value: W,
            lifetime: u64,
            src: Vec<Shape<V>>, // reversed: pop() yields next child
            built: Vec<Shape<W>>,
        }
        let (value, lifetime, children) = self.into_parts();
        let mut stack: Vec<Frame<V, W>> = vec![Frame {
            value: f(value),
            lifetime,
            src: children.into_iter().rev().collect(),
            built: Vec::new(),
        }];
        loop {
            let has_next = stack
                .last()
                .map(|frame| !frame.src.is_empty())
                .unwrap_or(false);
            if has_next {
                let child = stack
                    .last_mut()
                    .expect("stack non-empty")
                    .src
                    .pop()
                    .expect("checked non-empty");
                let (cv, clt, cchildren) = child.into_parts();
                stack.push(Frame {
                    value: f(cv),
                    lifetime: clt,
                    src: cchildren.into_iter().rev().collect(),
                    built: Vec::new(),
                });
            } else {
                let frame = stack.pop().expect("stack non-empty");
                let shape = Shape {
                    value: frame.value,
                    lifetime: frame.lifetime,
                    children: frame.built,
                };
                match stack.last_mut() {
                    Some(parent) => parent.built.push(shape),
                    None => return shape,
                }
            }
        }
    }

    /// The subshape at `path`, or `None` if the path leaves the shape.
    pub fn subshape(&self, path: &Path) -> Option<&Shape<V>> {
        let mut shape = self;
        for &index in path.indices() {
            shape = shape.children.get(index)?;
        }
        Some(shape)
    }
}

/// Iterative drop for shapes: dismantle with an explicit stack so
/// dropping a very deep shape does not overflow the call stack.
impl<V> Drop for Shape<V> {
    fn drop(&mut self) {
        let mut stack: Vec<Shape<V>> = std::mem::take(&mut self.children);
        while let Some(mut shape) = stack.pop() {
            stack.append(&mut shape.children);
        }
    }
}

impl<V> Tree<V> {
    /// Ingests an external [`Shape`] into a `Tree`, consuming the
    /// shape and preserving its structure and lifetimes — the
    /// "natural transformation" from observed trees to letless trees.
    ///
    /// A node with lifetime `0` is ingested as a hole, and its whole
    /// subshape becomes a hole skeleton (values discarded). The
    /// result is an observation snapshot at generation 0.
    /// Iterative (explicit stack), so deep shapes are safe.
    pub fn ingest(shape: Shape<V>) -> Tree<V> {
        struct Frame<V> {
            value: Option<V>, // None for holes
            remaining: u64,
            dead: bool,
            src: Vec<Shape<V>>, // reversed
            built: Vec<Node<V>>,
        }
        let (value, lifetime, children) = shape.into_parts();
        let dead = lifetime == 0;
        let root_value = if dead {
            drop(value);
            None
        } else {
            Some(value)
        };
        let mut stack: Vec<Frame<V>> = vec![Frame {
            value: root_value,
            remaining: if dead { 0 } else { lifetime },
            dead,
            src: children.into_iter().rev().collect(),
            built: Vec::new(),
        }];
        loop {
            let has_next = stack
                .last()
                .map(|frame| !frame.src.is_empty())
                .unwrap_or(false);
            if has_next {
                let (parent_dead, child) = {
                    let top = stack.last_mut().expect("stack non-empty");
                    (top.dead, top.src.pop().expect("checked non-empty"))
                };
                let (cv, clt, cchildren) = child.into_parts();
                let cdead = parent_dead || clt == 0;
                let cvalue = if cdead {
                    drop(cv);
                    None
                } else {
                    Some(cv)
                };
                stack.push(Frame {
                    value: cvalue,
                    remaining: if cdead { 0 } else { clt },
                    dead: cdead,
                    src: cchildren.into_iter().rev().collect(),
                    built: Vec::new(),
                });
            } else {
                let frame = stack.pop().expect("stack non-empty");
                let node = Node {
                    value: frame.value,
                    remaining: frame.remaining,
                    children: frame.built,
                };
                match stack.last_mut() {
                    Some(parent) => parent.built.push(node),
                    None => {
                        return Tree {
                            root: node,
                            generation: 0,
                        }
                    }
                }
            }
        }
    }

    /// Maps every living value, preserving structure, lifetimes and
    /// the current generation. Holes stay holes (skeleton kept).
    /// Iterative (explicit stack), so deep trees are safe.
    pub fn map<W>(self, mut f: impl FnMut(V) -> W) -> Tree<W> {
        struct Frame<V, W> {
            value: Option<W>,
            remaining: u64,
            src: Vec<Node<V>>, // reversed
            built: Vec<Node<W>>,
        }
        let mut this = self;
        let generation = this.generation;
        let root = std::mem::replace(&mut this.root, Node::hole());
        let (value, remaining, children) = root.into_parts();
        let mut stack: Vec<Frame<V, W>> = vec![Frame {
            value: value.map(&mut f),
            remaining,
            src: children.into_iter().rev().collect(),
            built: Vec::new(),
        }];
        loop {
            let has_next = stack
                .last()
                .map(|frame| !frame.src.is_empty())
                .unwrap_or(false);
            if has_next {
                let child = stack
                    .last_mut()
                    .expect("stack non-empty")
                    .src
                    .pop()
                    .expect("checked non-empty");
                let (value, remaining, children) = child.into_parts();
                stack.push(Frame {
                    value: value.map(&mut f),
                    remaining,
                    src: children.into_iter().rev().collect(),
                    built: Vec::new(),
                });
            } else {
                let frame = stack.pop().expect("stack non-empty");
                let node = Node {
                    value: frame.value,
                    remaining: frame.remaining,
                    children: frame.built,
                };
                match stack.last_mut() {
                    Some(parent) => parent.built.push(node),
                    None => {
                        return Tree {
                            root: node,
                            generation,
                        }
                    }
                }
            }
        }
    }
}

/// One mismatch found by [`Tree::audit`], reported at the root of
/// the diverging region only (the inside of a subtree present on
/// only one side is not enumerated).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AuditMismatch {
    /// Both sides are alive at `path` but hold different values.
    ValueDiffers {
        /// Path of the differing node.
        path: Path,
    },
    /// Alive in `self`, but a hole or absent in the other tree.
    OnlyInSelf {
        /// Path of the node (root of the missing region).
        path: Path,
    },
    /// Alive in the other tree, but a hole or absent in `self`.
    OnlyInOther {
        /// Path of the node (root of the missing region).
        path: Path,
    },
    /// Both sides are alive at `path`, or both sides are holes at
    /// `path` (hole skeletons are compared structurally too), but
    /// they have different child counts. Extra children that are
    /// holes are reported only by this variant, never by
    /// `OnlyInSelf` / `OnlyInOther` (those require a living node).
    StructureDiffers {
        /// Path of the node whose child counts differ.
        path: Path,
        /// Number of children in `self`.
        self_children: usize,
        /// Number of children in the other tree.
        other_children: usize,
    },
}

/// Result of [`Tree::audit`]: how many node pairs were compared,
/// how many agreed, and the mismatches (each at a divergence root).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct AuditReport {
    /// Number of node pairs visited in parallel.
    pub compared: usize,
    /// Number of visited pairs that agreed (both alive with equal
    /// values, or both holes).
    pub agreements: usize,
    /// Mismatches, in depth-first order.
    pub mismatches: Vec<AuditMismatch>,
}

impl AuditReport {
    /// Whether no mismatches were found.
    pub fn is_clean(&self) -> bool {
        self.mismatches.is_empty()
    }
}

impl<V: PartialEq> Tree<V> {
    /// Audits this tree against another observation of (allegedly)
    /// the same tree — e.g. one tree ingested from the DOM and one
    /// from rendered pixels. The two trees are walked in parallel
    /// by path; mismatches are reported only at the root of each
    /// diverging region. Iterative (explicit stack).
    ///
    /// When both sides are holes at a path, the hole skeletons below
    /// it are still compared structurally: differing child counts
    /// there are reported as
    /// [`AuditMismatch::StructureDiffers`]. Extra children are
    /// reported as [`AuditMismatch::OnlyInSelf`] /
    /// [`AuditMismatch::OnlyInOther`] only when the extra child is
    /// alive on that side; extra hole children are covered by
    /// `StructureDiffers` alone.
    pub fn audit(&self, other: &Tree<V>) -> AuditReport {
        let mut report = AuditReport::default();
        let mut stack: Vec<(Path, &Node<V>, &Node<V>)> =
            vec![(Path::root(), &self.root, &other.root)];
        while let Some((path, a, b)) = stack.pop() {
            report.compared += 1;
            match (a.is_alive(), b.is_alive()) {
                (true, true) => {
                    if a.value() == b.value() {
                        report.agreements += 1;
                    } else {
                        report
                            .mismatches
                            .push(AuditMismatch::ValueDiffers { path: path.clone() });
                    }
                    let ac = a.children.len();
                    let bc = b.children.len();
                    if ac != bc {
                        report.mismatches.push(AuditMismatch::StructureDiffers {
                            path: path.clone(),
                            self_children: ac,
                            other_children: bc,
                        });
                        // Extra children are divergence roots too —
                        // but only living ones: `OnlyIn*` requires the
                        // node to be alive on that side. Extra hole
                        // children are reported by `StructureDiffers`
                        // alone.
                        for i in bc..ac {
                            if a.children[i].is_alive() {
                                report.mismatches.push(AuditMismatch::OnlyInSelf {
                                    path: path.child(i),
                                });
                            }
                        }
                        for i in ac..bc {
                            if b.children[i].is_alive() {
                                report.mismatches.push(AuditMismatch::OnlyInOther {
                                    path: path.child(i),
                                });
                            }
                        }
                    }
                    let common = ac.min(bc);
                    for i in (0..common).rev() {
                        stack.push((path.child(i), &a.children[i], &b.children[i]));
                    }
                }
                (true, false) => {
                    report.mismatches.push(AuditMismatch::OnlyInSelf { path });
                }
                (false, true) => {
                    report.mismatches.push(AuditMismatch::OnlyInOther { path });
                }
                (false, false) => {
                    // Both holes: the values agree (both absent), but
                    // hole skeletons are still compared structurally:
                    // descend into the skeletons and report differing
                    // child counts as `StructureDiffers`, so two
                    // observations whose total node counts differ
                    // inside a hole region are never reported clean.
                    let ac = a.children.len();
                    let bc = b.children.len();
                    if ac != bc {
                        report.mismatches.push(AuditMismatch::StructureDiffers {
                            path: path.clone(),
                            self_children: ac,
                            other_children: bc,
                        });
                        // Extra children are necessarily holes (hole
                        // invariant), so they get no `OnlyIn*`
                        // entries: `OnlyIn*` requires a living node.
                    } else {
                        report.agreements += 1;
                    }
                    let common = ac.min(bc);
                    for i in (0..common).rev() {
                        stack.push((path.child(i), &a.children[i], &b.children[i]));
                    }
                }
            }
        }
        report
    }
}

/// Iterative drop: dismantle the tree with an explicit stack so
/// dropping a very deep tree does not overflow the call stack.
/// (`Node` also has its own iterative `Drop`, which covers drop
/// paths that do not go through `Tree`; this impl keeps the
/// `Tree`-level dismantling explicit as well.)
impl<V> Drop for Tree<V> {
    fn drop(&mut self) {
        let mut stack: Vec<Node<V>> = std::mem::take(&mut self.root.children);
        while let Some(mut node) = stack.pop() {
            stack.append(&mut node.children);
            // `node` now has no children and drops shallowly.
        }
    }
}

/// Iterative (explicit stack) pre-order hole collection. Holes are
/// traversed into as well: an expiry skeleton's descendants are all
/// holes and are all enumerated.
fn collect_holes<V>(node: &Node<V>, path: &Path, out: &mut Vec<Path>) {
    let mut stack: Vec<(Path, &Node<V>)> = vec![(path.clone(), node)];
    while let Some((p, n)) = stack.pop() {
        if !n.is_alive() {
            out.push(p.clone());
        }
        for (i, child) in n.children.iter().enumerate().rev() {
            stack.push((p.child(i), child));
        }
    }
}

/// Iterative (explicit stack) node counting over the whole
/// structure, including hole skeletons.
fn count_nodes<V>(node: &Node<V>, total: &mut usize, alive: &mut usize) {
    let mut stack: Vec<&Node<V>> = vec![node];
    while let Some(n) = stack.pop() {
        *total += 1;
        if n.is_alive() {
            *alive += 1;
        }
        for child in n.children.iter().rev() {
            stack.push(child);
        }
    }
}

/// Depth-first iterator over living nodes; see [`Tree::iter`].
#[derive(Debug)]
pub struct Iter<'a, V> {
    stack: Vec<(Path, &'a Node<V>)>,
}

impl<'a, V> Iterator for Iter<'a, V> {
    type Item = (Path, &'a V);

    fn next(&mut self) -> Option<Self::Item> {
        while let Some((path, node)) = self.stack.pop() {
            if !node.is_alive() {
                continue;
            }
            // Push children in reverse so they are visited in index order.
            for (i, child) in node.children.iter().enumerate().rev() {
                self.stack.push((path.child(i), child));
            }
            return node.value.as_ref().map(|v| (path, v));
        }
        None
    }
}

/// Depth-first iterator over holes; see [`Tree::iter_holes`].
#[derive(Debug)]
pub struct HoleIter<'a, V> {
    stack: Vec<(Path, &'a Node<V>)>,
}

impl<'a, V> Iterator for HoleIter<'a, V> {
    type Item = Path;

    fn next(&mut self) -> Option<Self::Item> {
        while let Some((path, node)) = self.stack.pop() {
            // Push children before returning, so the skeleton below
            // a hole is visited by later calls too.
            for (i, child) in node.children.iter().enumerate().rev() {
                self.stack.push((path.child(i), child));
            }
            if !node.is_alive() {
                return Some(path);
            }
        }
        None
    }
}

/// A zipper over a [`Tree`]: traversal along the child axis, the sibling
/// axis and back to the root.
///
/// Movement is structural: a cursor may sit on a hole (so the hole can be
/// inspected), but [`Cursor::get`] then fails with [`Error::Hole`].
/// Movement that would leave the tree fails with [`Error::OutOfBounds`]
/// and leaves the cursor where it was.
#[derive(Debug, Clone)]
pub struct Cursor<'a, V> {
    tree: &'a Tree<V>,
    path: Path,
}

impl<'a, V> Cursor<'a, V> {
    /// The cursor's current path.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// The value at the cursor position.
    pub fn get(&self) -> Result<&'a V> {
        self.tree.get(&self.path)
    }

    /// Whether the cursor sits on a living node.
    pub fn is_alive(&self) -> bool {
        self.tree.is_alive(&self.path)
    }

    /// Moves to the `index`-th child.
    pub fn descend(&mut self, index: usize) -> Result<()> {
        let next = self.path.child(index);
        let _ = self.tree.node_at(&next)?;
        self.path = next;
        Ok(())
    }

    /// Moves to the parent. Fails with [`Error::OutOfBounds`] at the root.
    pub fn ascend(&mut self) -> Result<()> {
        match self.path.parent() {
            Some(parent) => {
                self.path = parent;
                Ok(())
            }
            None => Err(Error::OutOfBounds {
                path: self.path.clone(),
            }),
        }
    }

    /// Moves sideways by `delta` siblings (negative = left).
    /// Fails with [`Error::OutOfBounds`] at the root or when the target
    /// sibling does not exist; the cursor does not move on failure.
    ///
    /// Failure normalization: *every* `across` failure — whatever the
    /// underlying reason (target index out of range, or the target
    /// path resolving through a hole skeleton, which would otherwise
    /// surface as [`Error::Hole`]) — is reported as
    /// [`Error::OutOfBounds`] carrying the target sibling's path.
    /// The error kind therefore never depends on the direction of
    /// the move or on whether an ancestor is a hole. (At the root,
    /// or when the target index cannot even be represented, the
    /// error carries the cursor's current path instead, since no
    /// target path exists.)
    pub fn across(&mut self, delta: isize) -> Result<()> {
        let Some(parent) = self.path.parent() else {
            return Err(Error::OutOfBounds {
                path: self.path.clone(),
            });
        };
        let current = *self.path.indices().last().expect("non-root has last");
        // Checked arithmetic via i128: extreme deltas (isize::MAX /
        // isize::MIN) must yield OutOfBounds, never overflow/panic,
        // and the cursor must not move on failure.
        let target = current as i128 + delta as i128;
        if target < 0 || target > usize::MAX as i128 {
            return Err(Error::OutOfBounds {
                path: self.path.clone(),
            });
        }
        let next = parent.child(target as usize);
        // Normalize any resolution failure (including `Error::Hole`
        // from a hole skeleton) to `OutOfBounds` at the target path.
        match self.tree.node_at(&next) {
            Ok(_) => {
                self.path = next;
                Ok(())
            }
            Err(_) => Err(Error::OutOfBounds { path: next }),
        }
    }

    /// Moves directly to the root.
    pub fn to_root(&mut self) {
        self.path = Path::root();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn root_roundtrip() {
        let tree: Tree<i32> = Tree::new(1);
        assert_eq!(tree.get(&Path::root()), Ok(&1));
        assert_eq!(tree.coverage().total, 1);
        assert_eq!(tree.coverage().alive, 1);
        assert!(tree.holes().is_empty());
    }

    #[test]
    fn out_of_bounds_is_distinct_from_hole() {
        let tree: Tree<i32> = Tree::new(1);
        assert_eq!(
            tree.get(&Path::from_slice(&[0])),
            Err(Error::OutOfBounds {
                path: Path::from_slice(&[0])
            })
        );
    }
}
