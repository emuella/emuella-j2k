//! Fallible storage for marker segments and their sparse indexes.

use super::{CodestreamError, Result};
use alloc::vec::Vec;

pub(super) fn header_vec<T>(capacity: usize) -> Result<Vec<T>> {
    let mut values = Vec::new();
    values
        .try_reserve_exact(capacity)
        .map_err(|_| CodestreamError::allocation_failed())?;
    Ok(values)
}

pub(super) trait HeaderList<T> {
    fn try_append_one(&mut self, item: T) -> Result<()>;
}

impl<T> HeaderList<T> for Vec<T> {
    fn try_append_one(&mut self, item: T) -> Result<()> {
        self.try_reserve(1)
            .map_err(|_| CodestreamError::allocation_failed())?;
        self.push(item);
        Ok(())
    }
}

pub(super) trait HeaderItems: Iterator + Sized {
    fn try_collect_header<T>(self) -> Result<Vec<T>>
    where
        Self: Iterator<Item = Result<T>>,
    {
        let mut items = header_vec(self.size_hint().0)?;
        for item in self {
            items.try_append_one(item?)?;
        }
        Ok(items)
    }

    fn collect_header(self) -> Result<Vec<Self::Item>> {
        let mut items = header_vec(self.size_hint().0)?;
        for item in self {
            items.try_append_one(item)?;
        }
        Ok(items)
    }
}

impl<I: Iterator> HeaderItems for I {}

/// An insert-only index. In increasing key order the vector itself is the
/// index. The first out-of-order insertion links the sorted prefix as an AVL
/// tree in linear time, once. Lookups and subsequent insertions take at most
/// logarithmic work. Storage grows only with the number of distinct keys.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct HeaderMap<K, V> {
    nodes: Vec<Node<K, V>>,
    /// EMPTY while the nodes are sorted, otherwise the root of the AVL tree.
    root: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Node<K, V> {
    key: K,
    value: V,
    children: [usize; 2],
    height: u8,
}

// No vector of non-zero-sized nodes can have an index this large.
const EMPTY: usize = usize::MAX;

impl<K, V> Default for HeaderMap<K, V> {
    fn default() -> Self {
        Self {
            nodes: Vec::new(),
            root: EMPTY,
        }
    }
}

impl<K: Ord, V> HeaderMap<K, V> {
    pub(crate) fn is_empty(&self) -> bool {
        self.nodes.is_empty()
    }

    pub(crate) fn len(&self) -> usize {
        self.nodes.len()
    }

    pub(crate) fn values(&self) -> impl Iterator<Item = &V> {
        self.nodes.iter().map(|node| &node.value)
    }

    pub(crate) fn entries(&self) -> impl Iterator<Item = (&K, &V)> {
        self.nodes.iter().map(|node| (&node.key, &node.value))
    }

    fn find(&self, key: &K) -> Option<usize> {
        if self.root == EMPTY {
            // Consecutive tile-parts usually name the same tile or the next.
            let (last, rest) = self.nodes.split_last()?;
            return match last.key.cmp(key) {
                core::cmp::Ordering::Equal => Some(rest.len()),
                core::cmp::Ordering::Less => None,
                core::cmp::Ordering::Greater => {
                    rest.binary_search_by(|node| node.key.cmp(key)).ok()
                }
            };
        }
        let mut at = self.root;
        while at != EMPTY {
            let node = &self.nodes[at];
            if node.key == *key {
                return Some(at);
            }
            at = node.children[usize::from(node.key < *key)];
        }
        None
    }

    pub(crate) fn get(&self, key: &K) -> Option<&V> {
        self.find(key).map(|at| &self.nodes[at].value)
    }

    pub(crate) fn get_mut(&mut self, key: &K) -> Option<&mut V> {
        self.find(key).map(|at| &mut self.nodes[at].value)
    }

    pub(crate) fn get_or_default(&mut self, key: K) -> Result<&mut V>
    where
        V: Default,
    {
        let at = match self.find(&key) {
            Some(at) => at,
            None => self.add(key, V::default())?,
        };
        Ok(&mut self.nodes[at].value)
    }

    /// Returns false for a duplicate key, leaving the first value intact.
    pub(crate) fn insert_once(&mut self, key: K, value: V) -> Result<bool> {
        if self.find(&key).is_some() {
            return Ok(false);
        }
        self.add(key, value)?;
        Ok(true)
    }

    pub(crate) fn set(&mut self, key: K, value: V) -> Result<()> {
        if let Some(at) = self.find(&key) {
            self.nodes[at].value = value;
        } else {
            self.add(key, value)?;
        }
        Ok(())
    }

    fn add(&mut self, key: K, value: V) -> Result<usize> {
        let at = self.nodes.len();
        self.nodes.try_append_one(Node {
            key,
            value,
            children: [EMPTY; 2],
            height: 1,
        })?;
        if self.root == EMPTY {
            if at == 0 || self.nodes[at - 1].key < self.nodes[at].key {
                return Ok(at);
            }
            // Growth succeeded. Link the prefix in place so iteration keeps
            // the original marker order.
            self.root = self.link_sorted(0, at);
        }
        self.root = self.link(self.root, at);
        Ok(at)
    }

    fn link_sorted(&mut self, start: usize, end: usize) -> usize {
        if start == end {
            return EMPTY;
        }
        let middle = start + (end - start) / 2;
        let left = self.link_sorted(start, middle);
        let right = self.link_sorted(middle + 1, end);
        self.nodes[middle].children = [left, right];
        self.update(middle);
        middle
    }

    fn height(&self, at: usize) -> u8 {
        self.nodes.get(at).map_or(0, |node| node.height)
    }

    fn update(&mut self, at: usize) {
        let [left, right] = self.nodes[at].children;
        self.nodes[at].height = 1 + self.height(left).max(self.height(right));
    }

    /// Lift the child on the taller side, leaving its inner subtree with
    /// the old root.
    fn rotate(&mut self, root: usize, side: usize) -> usize {
        let child = self.nodes[root].children[side];
        self.nodes[root].children[side] = self.nodes[child].children[1 - side];
        self.nodes[child].children[1 - side] = root;
        self.update(root);
        self.update(child);
        child
    }

    // The stack is bounded by the height of a balanced tree, below 100
    // even with 64-bit indices. Only indices travel down the stack.
    fn link(&mut self, root: usize, at: usize) -> usize {
        if root == EMPTY {
            return at;
        }
        let side = usize::from(self.nodes[root].key < self.nodes[at].key);
        let child = self.link(self.nodes[root].children[side], at);
        self.nodes[root].children[side] = child;
        if self.height(child) <= 1 + self.height(self.nodes[root].children[1 - side]) {
            self.update(root);
            return root;
        }
        let children = self.nodes[child].children;
        if self.height(children[1 - side]) > self.height(children[side]) {
            self.nodes[root].children[side] = self.rotate(child, 1 - side);
        }
        self.rotate(root, side)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::collections::BTreeMap;

    #[test]
    fn only_a_new_out_of_order_key_needs_the_tree() {
        let mut map = HeaderMap::<u16, usize>::default();
        for key in (0..2048).step_by(2) {
            *map.get_or_default(key).unwrap() = usize::from(key);
        }
        assert!(!map.insert_once(42, 0).unwrap());
        map.set(44, 99).unwrap();
        assert_eq!(map.get(&43), None);
        assert_eq!(map.root, EMPTY);

        // Link the prefix, then keep inserting between its keys. Existing
        // values and the order in which the keys first appeared must survive.
        for key in (1..2048).step_by(2) {
            assert!(map.insert_once(key, usize::from(key)).unwrap());
            if key == 1 {
                assert_ne!(map.root, EMPTY);
                height(&map, map.root);
            }
        }
        height(&map, map.root);
        let order = (0..2048).step_by(2).chain((1..2048).step_by(2));
        assert!(map.entries().map(|(&key, _)| key).eq(order));
        for key in 0..2048 {
            let expected = if key == 44 { 99 } else { usize::from(key) };
            assert_eq!(map.get(&key), Some(&expected));
        }
    }

    // Check the actual heights, including each subtree's balance, independently
    // of the cached values used for insertion.
    fn height(map: &HeaderMap<u16, usize>, root: usize) -> u8 {
        if root == EMPTY {
            return 0;
        }
        let node = &map.nodes[root];
        let [left, right] = node.children.map(|child| height(map, child));
        assert!(left.abs_diff(right) <= 1);
        assert_eq!(node.height, 1 + left.max(right));
        node.height
    }

    #[test]
    fn sparse_indexes_stay_balanced_in_any_marker_order() {
        let mut keys: Vec<_> = (0..=u16::MAX).collect();
        for order in 0..3 {
            match order {
                1 => keys.reverse(),
                2 => keys.iter_mut().for_each(|key| *key = key.reverse_bits()),
                _ => {}
            }
            let mut map = HeaderMap::default();
            let mut expected = BTreeMap::new();
            for (position, &key) in keys.iter().enumerate() {
                assert!(map.insert_once(key, position).unwrap());
                expected.insert(key, position);
                assert!(!map.insert_once(key, 0).unwrap());
                *map.get_or_default(key).unwrap() += 1;
                *expected.get_mut(&key).unwrap() += 1;
                if map.len().is_power_of_two() {
                    if map.root == EMPTY {
                        assert!(map.entries().map(|(key, _)| key).is_sorted());
                    } else {
                        assert!(u32::from(height(&map, map.root)) <= 2 * map.len().ilog2() + 1);
                    }
                }
            }
            assert_eq!(map.len(), expected.len());
            for (key, value) in expected {
                assert_eq!(map.get(&key), Some(&value));
            }
        }
    }
}
