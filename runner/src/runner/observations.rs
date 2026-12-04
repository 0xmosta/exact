use exact_kernel::{id::IdMap, NodeKey};

/// A small observation table can keep spare capacity across mounts.
pub(super) const COMPACT_FLOOR: usize = 64;

#[derive(Debug)]
pub(super) struct Observations<T> {
    entries: IdMap<NodeKey, T>,
    // HashMap::capacity reports len + growth left. Tombstones lower it without
    // releasing the backing buckets walked by retain and iteration.
    peak_capacity: usize,
}

impl<T> Default for Observations<T> {
    fn default() -> Self {
        Self {
            entries: IdMap::default(),
            peak_capacity: 0,
        }
    }
}

impl<T> Observations<T> {
    pub(super) fn iter(&self) -> impl Iterator<Item = (NodeKey, &T)> {
        self.entries.iter().map(|(&key, value)| (key, value))
    }

    pub(super) fn get_mut(&mut self, key: NodeKey) -> Option<&mut T> {
        self.entries.get_mut(&key)
    }

    pub(super) fn get(&self, key: NodeKey) -> Option<&T> {
        self.entries.get(&key)
    }

    pub(super) fn insert(&mut self, key: NodeKey, value: T) {
        let previous = self.entries.insert(key, value);
        debug_assert!(previous.is_none(), "duplicate observation for {key:?}");
        self.peak_capacity = self.peak_capacity.max(self.entries.capacity());
    }

    pub(super) fn remove(&mut self, key: NodeKey) {
        self.entries.remove(&key);
    }

    pub(super) fn clear(&mut self) {
        self.entries.clear();
        self.compact();
    }

    pub(super) fn retain(&mut self, mut live: impl FnMut(NodeKey) -> bool) {
        if !self.entries.is_empty() {
            self.entries.retain(|&key, _| live(key));
        }
        self.compact();
    }

    pub(super) fn compact(&mut self) {
        debug_assert!(self.entries.capacity() <= self.peak_capacity);
        if self.peak_capacity <= COMPACT_FLOOR {
            return;
        }
        let len = self.entries.len();
        if len == 0 {
            *self = Self::default();
        } else if len.saturating_mul(4) < self.peak_capacity {
            let mut rebuilt =
                IdMap::with_capacity_and_hasher(len.saturating_mul(2), Default::default());
            rebuilt.extend(self.entries.drain());
            self.entries = rebuilt;
            self.peak_capacity = self.entries.capacity();
        }
        debug_assert!(self.entries.capacity() <= self.peak_capacity);
        debug_assert!(
            self.peak_capacity <= COMPACT_FLOOR || self.peak_capacity <= len.saturating_mul(4)
        );
    }

    #[cfg(test)]
    pub(super) fn len(&self) -> usize {
        self.entries.len()
    }

    #[cfg(test)]
    pub(super) fn capacity(&self) -> usize {
        self.entries.capacity()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compaction_releases_tombstone_heavy_table() {
        let mut observations = Observations::default();
        for i in 0..7_168u32 {
            observations.insert(
                NodeKey {
                    index: i * 4,
                    generation: 0,
                },
                i,
            );
        }
        assert!(observations.capacity() >= 7_168);

        // Removing the earlier entries in iteration order leaves tombstones
        // across the densely occupied table.
        let (keeper, value) = observations.iter().last().map(|(k, &v)| (k, v)).unwrap();
        observations.retain(|key| key == keeper);
        assert_eq!(observations.len(), 1);
        assert_eq!(observations.get(keeper), Some(&value));

        // Clear the tombstones without releasing backing buckets so capacity
        // reports the actual allocation left by retain.
        observations.entries.clear();
        assert!(observations.capacity() <= COMPACT_FLOOR);
    }
}
