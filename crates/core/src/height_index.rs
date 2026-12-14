//! Scroll geometry is estimated. Reading position belongs to source anchors.
use std::collections::HashMap;

// The low Fenwick nodes live with their rows. Only ancestors spanning
// multiple pages need separate entries when a distant row is measured.
const PAGE: usize = 128;

#[derive(Debug, Clone)]
struct Page {
    heights: [f32; PAGE],
    sums: [f64; PAGE],
}

#[derive(Debug, Clone)]
pub struct HeightIndex {
    count: usize,
    estimate: f32,
    pages: HashMap<usize, Box<Page>>,
    ancestors: HashMap<usize, f64>,
}

impl HeightIndex {
    pub fn new(count: usize, estimate: f32) -> Self {
        Self {
            count,
            estimate: if estimate.is_finite() && estimate > 0.0 {
                estimate
            } else {
                20.0
            },
            pages: HashMap::new(),
            ancestors: HashMap::new(),
        }
    }

    // Only the difference from the implicit uniform tree needs storage.
    fn sum(&self, i: usize) -> f64 {
        let width = i.isolate_lowest_one();
        let delta = if width >= PAGE {
            self.ancestors.get(&i).copied().unwrap_or_default()
        } else {
            self.pages.get(&(i / PAGE)).map_or(0., |p| p.sums[i % PAGE])
        };
        width as f64 * self.estimate as f64 + delta
    }

    pub fn update(&mut self, index: usize, height: f32) -> Result<(), &'static str> {
        if index >= self.count || !height.is_finite() || height <= 0.0 {
            return Err("invalid row height");
        }
        let page = index / PAGE;
        if height == self.estimate && !self.pages.contains_key(&page) {
            return Ok(());
        }
        let block = self.pages.entry(page).or_insert_with(|| {
            Box::new(Page {
                heights: [self.estimate; PAGE],
                sums: [0.; PAGE],
            })
        });
        let old = std::mem::replace(&mut block.heights[index % PAGE], height);
        if old == height {
            return Ok(());
        }
        let delta = height as f64 - old as f64;
        let mut i = index + 1;
        while i <= self.count {
            if i.is_multiple_of(PAGE) {
                *self.ancestors.entry(i).or_default() += delta;
            } else {
                block.sums[i % PAGE] += delta;
            }
            let Some(next) = i.checked_add(i.isolate_lowest_one()) else {
                break;
            };
            i = next;
        }
        Ok(())
    }

    pub fn prefix(&self, count: usize) -> f32 {
        let mut i = count.min(self.count);
        let mut sum = 0.;
        while i > 0 {
            sum += self.sum(i);
            i &= i - 1;
        }
        sum as f32
    }

    pub fn total(&self) -> f32 {
        self.prefix(self.count)
    }

    pub fn locate(&self, y: f32) -> (usize, f32) {
        if self.count == 0 {
            return (0, 0.);
        }
        let y = if y.is_finite() {
            y.clamp(0., self.total()) as f64
        } else {
            0.
        };
        let mut index = 0;
        let mut sum = 0.;
        let mut bit = 1usize << self.count.ilog2();
        while bit > 0 {
            let next = index + bit;
            if next <= self.count {
                let end = sum + self.sum(next);
                if end <= y {
                    index = next;
                    sum = end;
                }
            }
            bit >>= 1;
        }
        let i = index.min(self.count - 1);
        let height = self
            .pages
            .get(&(i / PAGE))
            .map_or(self.estimate, |p| p.heights[i % PAGE]);
        (
            i,
            (y - self.prefix(i) as f64).clamp(0., height as f64) as f32,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn distant_updates_allocate_only_touched_pages() {
        let mut index = HeightIndex::new(1_000_000, 20.);
        index.update(500_000, 20.).unwrap();
        assert!(index.pages.is_empty() && index.ancestors.is_empty());
        for i in [0, 1, 999_999] {
            index.update(i, 24.).unwrap();
        }
        assert_eq!(index.pages.len(), 2);
        assert_eq!(index.total(), 20_000_012.);
    }
}
