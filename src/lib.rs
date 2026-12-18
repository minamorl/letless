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
//!   remaining lifetime reaches zero is destroyed together with all of its
//!   descendants, leaving a hole. Extension is explicit ([`Tree::extend`])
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
/// value, zero remaining lifetime and no children.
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

    /// The child nodes (empty for holes).
    pub fn children(&self) -> &[Node<V>] {
        &self.children
    }

    fn kill(&mut self) {
        self.value = None;
        self.remaining = 0;
        self.children.clear();
    }

    fn advance(&mut self, generations: u64) {
        if generations == 0 || !self.is_alive() {
            return;
        }
        if generations >= self.remaining {
            self.kill();
            return;
        }
        self.remaining -= generations;
        for child in &mut self.children {
            child.advance(generations);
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

    fn node_at(&self, path: &Path) -> Result<&Node<V>> {
        let mut node = &self.root;
        for &index in path.indices() {
            node = node
                .children
                .get(index)
                .ok_or_else(|| Error::OutOfBounds { path: path.clone() })?;
        }
        Ok(node)
    }

    fn node_at_mut(&mut self, path: &Path) -> Result<&mut Node<V>> {
        let mut node = &mut self.root;
        for &index in path.indices() {
            node = node
                .children
                .get_mut(index)
                .ok_or(Error::OutOfBounds { path: path.clone() })?;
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
    /// a node whose remaining lifetime reaches zero is destroyed and
    /// becomes a hole, and all of its descendants are destroyed with it.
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
    /// [`Error::DeadNode`] if the parent is a hole or the subtree root is
    /// a hole, [`Error::OutOfBounds`] if the parent path addresses no node.
    pub fn adopt(&mut self, parent: &Path, subtree: Tree<V>) -> Result<Path> {
        if !subtree.root.is_alive() {
            return Err(Error::DeadNode { path: Path::root() });
        }
        let parent_node = self.node_at(parent)?;
        if !parent_node.is_alive() {
            return Err(Error::DeadNode {
                path: parent.clone(),
            });
        }
        let index = parent_node.children.len();
        let node = self.node_at_mut(parent)?;
        node.children.push(subtree.root);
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

fn collect_holes<V>(node: &Node<V>, path: &Path, out: &mut Vec<Path>) {
    if !node.is_alive() {
        out.push(path.clone());
        return;
    }
    for (i, child) in node.children.iter().enumerate() {
        collect_holes(child, &path.child(i), out);
    }
}

fn count_nodes<V>(node: &Node<V>, total: &mut usize, alive: &mut usize) {
    *total += 1;
    if node.is_alive() {
        *alive += 1;
        for child in &node.children {
            count_nodes(child, total, alive);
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
            if !node.is_alive() {
                return Some(path);
            }
            for (i, child) in node.children.iter().enumerate().rev() {
                self.stack.push((path.child(i), child));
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
    pub fn across(&mut self, delta: isize) -> Result<()> {
        let Some(parent) = self.path.parent() else {
            return Err(Error::OutOfBounds {
                path: self.path.clone(),
            });
        };
        let current = *self.path.indices().last().expect("non-root has last");
        let target = current as isize + delta;
        if target < 0 {
            return Err(Error::OutOfBounds {
                path: self.path.clone(),
            });
        }
        let next = parent.child(target as usize);
        let _ = self.tree.node_at(&next)?;
        self.path = next;
        Ok(())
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
