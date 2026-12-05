//! Port of Chunky's `RegionCache`: chunks this plugin already generated, per world.

use std::collections::HashMap;

#[derive(Default)]
pub struct WorldState {
    regions: HashMap<(i32, i32), [u64; 16]>,
}

fn locate(x: i32, z: i32) -> ((i32, i32), usize) {
    let index = usize::try_from((x & 0x1F) * 32 + (z & 0x1F)).unwrap_or(0);
    ((x >> 5, z >> 5), index)
}

impl WorldState {
    pub fn set_generated(&mut self, x: i32, z: i32) {
        let (region, index) = locate(x, z);
        self.regions.entry(region).or_default()[index / 64] |= 1 << (index % 64);
    }

    pub fn is_generated(&self, x: i32, z: i32) -> bool {
        let (region, index) = locate(x, z);
        self.regions
            .get(&region)
            .is_some_and(|bits| bits[index / 64] & (1 << (index % 64)) != 0)
    }
}

#[derive(Default)]
pub struct RegionCache {
    worlds: HashMap<String, WorldState>,
}

impl RegionCache {
    pub fn world(&mut self, world: &str) -> &mut WorldState {
        self.worlds.entry(world.to_string()).or_default()
    }

    pub fn clear(&mut self, world: &str) {
        self.worlds.remove(world);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::iterator::ConcentricIterator;
    use crate::selection::SelectionBuilder;

    // Ported from Chunky's RegionCacheTest.
    #[test]
    fn remembers_generated_chunks() {
        let mut builder = SelectionBuilder::new("world");
        builder.radius(16.0);
        let selection = builder.build();
        let mut cache = RegionCache::default();
        let state = cache.world("world");
        ConcentricIterator::new(&selection, 0).for_each(|c| state.set_generated(c.x, c.z));
        assert!(ConcentricIterator::new(&selection, 0).all(|c| state.is_generated(c.x, c.z)));
        assert!(!state.is_generated(100, 100));
    }
}
