//! Seçili öğeler kümesi. Her değişiklik yeni bir damga alır; seçimden türeyen toplamlar
//! damgaya bakarak bayatladığını anlar.

use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

use egui::ahash::AHashSet;

static NEXT: AtomicU64 = AtomicU64::new(1);

/// Süreç boyunca bir daha verilmeyen sayı
pub fn stamp() -> u64 {
    NEXT.fetch_add(1, Relaxed)
}

#[derive(Clone, Default)]
pub struct Selection {
    set: AHashSet<usize>,
    stamp: u64,
}

impl Selection {
    pub fn stamp(&self) -> u64 {
        self.stamp
    }

    pub fn is_empty(&self) -> bool {
        self.set.is_empty()
    }

    pub fn contains(&self, i: &usize) -> bool {
        self.set.contains(i)
    }

    pub fn iter(&self) -> impl Iterator<Item = &usize> {
        self.set.iter()
    }

    pub fn insert(&mut self, i: usize) -> bool {
        let changed = self.set.insert(i);
        if changed {
            self.stamp = stamp();
        }
        changed
    }

    pub fn remove(&mut self, i: &usize) -> bool {
        let changed = self.set.remove(i);
        if changed {
            self.stamp = stamp();
        }
        changed
    }

    pub fn clear(&mut self) {
        if !self.set.is_empty() {
            self.set.clear();
            self.stamp = stamp();
        }
    }
}

impl Extend<usize> for Selection {
    fn extend<I: IntoIterator<Item = usize>>(&mut self, items: I) {
        self.set.extend(items);
        self.stamp = stamp();
    }
}

impl FromIterator<usize> for Selection {
    fn from_iter<I: IntoIterator<Item = usize>>(items: I) -> Self {
        Selection { set: items.into_iter().collect(), stamp: stamp() }
    }
}

/// Seçimin görünümdeki özeti
#[derive(Clone, Copy, Default, PartialEq, Debug)]
pub struct Totals {
    pub count: usize,
    pub size: u64,
    /// Görünümde en üstteki seçili öğe
    pub first: Option<usize>,
}
