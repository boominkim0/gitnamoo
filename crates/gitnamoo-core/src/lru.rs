//! Tiny bounded cache (clock-ish LRU) to cap memory for lazily loaded text.

use std::collections::HashMap;
use std::hash::Hash;
use std::num::NonZeroUsize;

pub struct Lru<K, V> {
    cap: usize,
    tick: u64,
    map: HashMap<K, (u64, V)>,
}

impl<K: Hash + Eq + Clone, V> Lru<K, V> {
    pub fn new(cap: NonZeroUsize) -> Self {
        Self { cap: cap.get(), tick: 0, map: HashMap::with_capacity(cap.get()) }
    }

    pub fn get(&mut self, k: &K) -> Option<&V> {
        self.tick += 1;
        let t = self.tick;
        self.map.get_mut(k).map(|e| {
            e.0 = t;
            &e.1
        })
    }

    pub fn put(&mut self, k: K, v: V) {
        if self.map.len() >= self.cap && !self.map.contains_key(&k) {
            // Evict the oldest quarter in one pass to keep eviction amortised O(1).
            let mut ticks: Vec<u64> = self.map.values().map(|e| e.0).collect();
            let cut_ix = self.cap / 4;
            let (_, cut, _) = ticks.select_nth_unstable(cut_ix);
            let cut = *cut;
            self.map.retain(|_, e| e.0 > cut);
        }
        self.tick += 1;
        self.map.insert(k, (self.tick, v));
    }

    pub fn len(&self) -> usize {
        self.map.len()
    }

    pub fn is_empty(&self) -> bool {
        self.map.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn bounded() {
        let mut l = Lru::new(NonZeroUsize::new(8).unwrap());
        for i in 0..100 {
            l.put(i, i);
        }
        assert!(l.len() <= 8);
        assert_eq!(l.get(&99), Some(&99));
    }
}
