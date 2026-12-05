//! Ports of Chunky's chunk iterators. Each one can resume from a count of finished chunks.

use std::collections::VecDeque;
use std::sync::OnceLock;

use crate::config::system_property;
use crate::selection::{ChunkCoord, Parameter, Selection};
use crate::shape::shape_type;

pub mod pattern {
    pub const CONCENTRIC: &str = "concentric";
    pub const LOOP: &str = "loop";
    pub const SPIRAL: &str = "spiral";
    pub const CSV: &str = "csv";
    pub const REGION: &str = "region";
    pub const WORLD: &str = "world";
    pub const STRIP: &str = "strip";
    pub const RING: &str = "ring";
    pub const ALL: [&str; 8] = [CONCENTRIC, LOOP, SPIRAL, CSV, REGION, WORLD, STRIP, RING];
}

pub trait ChunkIterator: Iterator<Item = ChunkCoord> + Send {
    fn total(&self) -> u64;
    fn name(&self) -> String;
    /// The `world` pattern needs a scan of existing chunks before it can run.
    fn needs_world_scan(&self) -> bool {
        false
    }
    fn fill(&mut self, _chunks: Vec<ChunkCoord>) {}
}

/// Port of `ChunkIteratorFactory.getChunkIterator`.
pub fn create(selection: &Selection, count: u64) -> Box<dyn ChunkIterator + Send> {
    let kind = selection.pattern.kind.as_str();
    if kind == pattern::WORLD {
        return Box::new(CsvIterator::world(selection));
    }
    if matches!(
        selection.shape.as_str(),
        shape_type::RECTANGLE | shape_type::ELLIPSE | shape_type::OVAL
    ) {
        return match kind {
            pattern::LOOP => Box::new(Loop2Iterator::new(selection, count)),
            _ => Box::new(StripIterator::new(selection, count)),
        };
    }
    match kind {
        pattern::LOOP => Box::new(Loop2Iterator::new(selection, count)),
        pattern::SPIRAL => Box::new(SpiralIterator::new(selection, count)),
        pattern::CSV => Box::new(CsvIterator::from_file(selection, count)),
        pattern::REGION => Box::new(RegionIterator::new(selection, count)),
        pattern::CONCENTRIC => Box::new(ConcentricIterator::new(selection, count)),
        pattern::STRIP => Box::new(StripIterator::new(selection, count)),
        _ => Box::new(RingIterator::new(selection, count)),
    }
}

fn square_total(diameter: i32) -> u64 {
    let d = u64::try_from(diameter).unwrap_or(0);
    d * d
}

#[expect(clippy::cast_possible_truncation, clippy::cast_precision_loss, reason = "Java floor(sqrt(long))")]
fn odd_diameter_finished(count: u64) -> i32 {
    let mut diameter = (count as f64).sqrt().floor() as i32;
    if diameter % 2 == 0 {
        diameter -= 1;
    }
    diameter
}

pub struct ConcentricIterator {
    x_center: i32,
    z_center: i32,
    radius_chunks: i32,
    total: u64,
    x: i32,
    z: i32,
    annulus: i32,
    span: i32,
    down: i32,
    left: i32,
    up: i32,
    right: i32,
    has_next: bool,
}

impl ConcentricIterator {
    #[expect(clippy::cast_possible_truncation, clippy::cast_possible_wrap, reason = "bounded by span")]
    pub fn new(selection: &Selection, count: u64) -> Self {
        let mut it = Self {
            x_center: selection.center_chunk_x,
            z_center: selection.center_chunk_z,
            radius_chunks: selection.radius_chunks_x,
            total: square_total(selection.diameter_chunks_x),
            x: selection.center_chunk_x,
            z: selection.center_chunk_z,
            annulus: 0,
            span: 0,
            down: 0,
            left: 0,
            up: 0,
            right: 0,
            has_next: true,
        };
        if count == 0 {
            return it;
        }
        let diameter_finished = odd_diameter_finished(count);
        it.annulus = diameter_finished / 2 + 1;
        it.x += it.annulus;
        it.z += it.annulus;
        it.span = 2 * it.annulus;
        let finished = i64::from(diameter_finished) * i64::from(diameter_finished);
        let mut perimeter = count as i64 - finished + 1;
        let span = i64::from(it.span);
        for side in [&mut it.down, &mut it.left, &mut it.up, &mut it.right] {
            let step = span.min(perimeter);
            *side += step as i32;
            perimeter -= step;
        }
        it.x += it.right - it.left;
        it.z += it.up - it.down;
        if it.annulus > it.radius_chunks {
            it.has_next = false;
        }
        it
    }
}

impl Iterator for ConcentricIterator {
    type Item = ChunkCoord;

    fn next(&mut self) -> Option<ChunkCoord> {
        if !self.has_next {
            return None;
        }
        let coord = ChunkCoord::new(self.x, self.z);
        if self.x == self.x_center + self.annulus && self.z == self.z_center + self.annulus {
            self.annulus += 1;
            self.x += 1;
            self.z += 1;
            if self.annulus > self.radius_chunks {
                self.has_next = false;
            }
            self.span = 2 * self.annulus;
            self.down = 0;
            self.left = 0;
            self.up = 0;
            self.right = 0;
        }
        if self.down < self.span {
            self.z -= 1;
            self.down += 1;
        } else if self.left < self.span {
            self.x -= 1;
            self.left += 1;
        } else if self.up < self.span {
            self.z += 1;
            self.up += 1;
        } else if self.right < self.span {
            self.x += 1;
            self.right += 1;
        }
        Some(coord)
    }
}

impl ChunkIterator for ConcentricIterator {
    fn total(&self) -> u64 {
        self.total
    }
    fn name(&self) -> String {
        pattern::CONCENTRIC.into()
    }
}

/// A fixed list of chunks, used for the `csv` and `world` patterns.
pub struct CsvIterator {
    chunks: VecDeque<ChunkCoord>,
    total: u64,
    name: String,
    world_scan: bool,
}

impl CsvIterator {
    /// Parses `x,z` lines; lines that don't hold two integers are skipped.
    pub fn parse(text: &str) -> VecDeque<ChunkCoord> {
        text.lines()
            .filter_map(|line| {
                let mut split = line.split(',');
                let x = split.next()?.parse().ok()?;
                let z = split.next()?.parse().ok()?;
                Some(ChunkCoord::new(x, z))
            })
            .collect()
    }

    fn from_file(selection: &Selection, count: u64) -> Self {
        let chunks = selection
            .pattern
            .value
            .as_ref()
            .and_then(|value| std::fs::read_to_string(crate::config::data_path(&format!("{value}.csv"))).ok())
            .map(|text| Self::parse(&text))
            .unwrap_or_default();
        let mut it = Self {
            total: chunks.len() as u64,
            chunks,
            name: selection.pattern.to_string(),
            world_scan: false,
        };
        let skip = usize::try_from(count).unwrap_or(usize::MAX).min(it.chunks.len());
        it.chunks.drain(..skip);
        it
    }

    /// The `world` pattern: saves its scan as `<world>.csv` and resumes as that csv.
    fn world(selection: &Selection) -> Self {
        Self {
            chunks: VecDeque::new(),
            total: 0,
            name: Parameter::new(pattern::CSV, Some(&world_file_name(&selection.world))).to_string(),
            world_scan: true,
        }
    }
}

/// The part of a world name after any namespace, used for `<world>.csv`.
pub fn world_file_name(world: &str) -> String {
    world[world.find(':').map_or(0, |i| i + 1)..].to_string()
}

impl Iterator for CsvIterator {
    type Item = ChunkCoord;
    fn next(&mut self) -> Option<ChunkCoord> {
        self.chunks.pop_front()
    }
}

impl ChunkIterator for CsvIterator {
    fn total(&self) -> u64 {
        self.total
    }
    fn name(&self) -> String {
        self.name.clone()
    }
    fn needs_world_scan(&self) -> bool {
        self.world_scan
    }
    fn fill(&mut self, chunks: Vec<ChunkCoord>) {
        self.total = chunks.len() as u64;
        self.chunks = chunks.into();
        self.world_scan = false;
    }
}

pub struct Loop2Iterator {
    x2: i32,
    z1: i32,
    z2: i32,
    total: u64,
    x: i32,
    z: i32,
    has_next: bool,
}

impl Loop2Iterator {
    #[expect(clippy::cast_possible_truncation, reason = "Java casts long to int")]
    pub fn new(selection: &Selection, count: u64) -> Self {
        let x1 = selection.center_chunk_x - selection.radius_chunks_x;
        let z1 = selection.center_chunk_z - selection.radius_chunks_z;
        let mut it = Self {
            x2: selection.center_chunk_x + selection.radius_chunks_x,
            z1,
            z2: selection.center_chunk_z + selection.radius_chunks_z,
            total: u64::try_from(i64::from(selection.diameter_chunks_x) * i64::from(selection.diameter_chunks_z))
                .unwrap_or(0),
            x: x1,
            z: z1,
            has_next: true,
        };
        if count == 0 {
            return it;
        }
        let diameter_z = u64::try_from(selection.diameter_chunks_z).unwrap_or(1).max(1);
        it.x = x1 + (count / diameter_z) as i32;
        it.z = z1 + (count % diameter_z) as i32;
        if it.x > it.x2 {
            it.has_next = false;
        }
        it
    }
}

impl Iterator for Loop2Iterator {
    type Item = ChunkCoord;
    fn next(&mut self) -> Option<ChunkCoord> {
        if !self.has_next {
            return None;
        }
        let coord = ChunkCoord::new(self.x, self.z);
        self.z += 1;
        if self.z > self.z2 {
            self.z = self.z1;
            self.x += 1;
            if self.x > self.x2 {
                self.has_next = false;
            }
        }
        Some(coord)
    }
}

impl ChunkIterator for Loop2Iterator {
    fn total(&self) -> u64 {
        self.total
    }
    fn name(&self) -> String {
        pattern::LOOP.into()
    }
}

/// Offsets of the 1024 chunks in a region in Hilbert curve order, matching Chunky's table.
pub fn hilbert_offsets() -> &'static [ChunkCoord; 1024] {
    static TABLE: OnceLock<[ChunkCoord; 1024]> = OnceLock::new();
    TABLE.get_or_init(|| {
        std::array::from_fn(|d| {
            let (mut x, mut z, mut t) = (0_i32, 0_i32, d);
            let mut s = 1;
            while s < 32 {
                let rx = i32::from(t & 2 != 0);
                let ry = i32::from((t ^ usize::from(rx == 1)) & 1 != 0);
                if ry == 0 {
                    if rx == 1 {
                        x = s - 1 - x;
                        z = s - 1 - z;
                    }
                    std::mem::swap(&mut x, &mut z);
                }
                x += s * rx;
                z += s * ry;
                t /= 4;
                s *= 2;
            }
            ChunkCoord::new(x, z)
        })
    })
}

struct RegionProgress {
    min_x: i32,
    min_z: i32,
    size_z: i32,
    total: i32,
    full: bool,
    current: i32,
    offset_x: i32,
    offset_z: i32,
    has_next: bool,
}

impl RegionProgress {
    #[expect(clippy::cast_possible_truncation, reason = "bounded by 1024")]
    fn new(bounds: [i32; 4], x: i32, z: i32, count: u64) -> Self {
        let [min_chunk_x, min_chunk_z, max_chunk_x, max_chunk_z] = bounds;
        let low_x = x << 5;
        let low_z = z << 5;
        let high_x = low_x + 31;
        let high_z = low_z + 31;
        let min_x = low_x.max(min_chunk_x);
        let min_z = low_z.max(min_chunk_z);
        let max_x = high_x.min(max_chunk_x);
        let max_z = high_z.min(max_chunk_z);
        let mut progress = Self {
            min_x,
            min_z,
            size_z: 0,
            total: 0,
            full: false,
            current: 0,
            offset_x: 0,
            offset_z: 0,
            has_next: true,
        };
        if min_x > high_x || min_z > high_z || max_x < low_x || max_z < low_z {
            progress.has_next = false;
        } else {
            progress.size_z = max_z - min_z + 1;
            progress.total = (max_x - min_x + 1) * progress.size_z;
            progress.full = progress.total == 1024;
        }
        if count == 0 {
            return progress;
        }
        progress.current = count.min(1024) as i32;
        if !progress.full && progress.size_z > 0 {
            progress.offset_x = progress.current / progress.size_z;
            progress.offset_z = progress.current % progress.size_z;
        }
        if progress.current >= progress.total {
            progress.has_next = false;
        }
        progress
    }

    fn next(&mut self) -> ChunkCoord {
        let coord = if self.full {
            let offset = hilbert_offsets()[usize::try_from(self.current).unwrap_or(0)];
            ChunkCoord::new(self.min_x + offset.x, self.min_z + offset.z)
        } else {
            let coord = ChunkCoord::new(self.min_x + self.offset_x, self.min_z + self.offset_z);
            self.offset_z += 1;
            if self.offset_z >= self.size_z {
                self.offset_z = 0;
                self.offset_x += 1;
            }
            coord
        };
        self.current += 1;
        if self.current >= self.total {
            self.has_next = false;
        }
        coord
    }
}

pub struct RegionIterator {
    center_region_x: i32,
    center_region_z: i32,
    radius_regions: i32,
    bounds: [i32; 4],
    total: u64,
    current: Option<RegionProgress>,
    region_x: i32,
    region_z: i32,
    annulus: i32,
    span: i32,
    down: i32,
    left: i32,
    up: i32,
    right: i32,
    has_next_region: bool,
    has_next: bool,
}

impl RegionIterator {
    pub fn new(selection: &Selection, count: u64) -> Self {
        let r = selection.radius_chunks_x;
        let mut it = Self {
            center_region_x: selection.center_region_x,
            center_region_z: selection.center_region_z,
            radius_regions: selection.radius_regions_x,
            bounds: [
                selection.center_chunk_x - r,
                selection.center_chunk_z - r,
                selection.center_chunk_x + r,
                selection.center_chunk_z + r,
            ],
            total: square_total(selection.diameter_chunks_x),
            current: None,
            region_x: selection.center_region_x,
            region_z: selection.center_region_z,
            annulus: 0,
            span: 0,
            down: 0,
            left: 0,
            up: 0,
            right: 0,
            has_next_region: true,
            has_next: true,
        };
        if count == 0 {
            it.current = it.next_region(0);
            return it;
        }
        let mut remaining = count;
        let mut estimated_diameter = odd_diameter_finished(count / 1024);
        if estimated_diameter > 2 {
            estimated_diameter -= 2;
            it.annulus = estimated_diameter / 2 + 1;
            it.region_x += it.annulus;
            it.region_z += it.annulus - 1;
            it.span = 2 * it.annulus;
            it.down += 1;
            let skip = u64::try_from(i64::from(estimated_diameter) * i64::from(estimated_diameter)).unwrap_or(0) * 1024;
            remaining = remaining.saturating_sub(skip);
        }
        let advance = |it: &mut Self, remaining: &mut u64| {
            it.current = it.next_region(*remaining);
            let used = it.current.as_ref().map_or(0, |p| u64::try_from(p.total).unwrap_or(0));
            *remaining -= (*remaining).min(used);
        };
        advance(&mut it, &mut remaining);
        while it.current.as_ref().is_some_and(|p| !p.has_next) {
            advance(&mut it, &mut remaining);
        }
        if it.current.is_none() {
            it.has_next = false;
        }
        it
    }

    fn next_region(&mut self, count: u64) -> Option<RegionProgress> {
        if !self.has_next_region {
            return None;
        }
        let progress = RegionProgress::new(self.bounds, self.region_x, self.region_z, count);
        if self.region_x == self.center_region_x + self.annulus
            && self.region_z == self.center_region_z + self.annulus
        {
            self.annulus += 1;
            self.region_x += 1;
            self.region_z += 1;
            if self.annulus > self.radius_regions {
                self.has_next_region = false;
            }
            self.span = 2 * self.annulus;
            self.down = 0;
            self.left = 0;
            self.up = 0;
            self.right = 0;
        }
        if self.down < self.span {
            self.region_z -= 1;
            self.down += 1;
        } else if self.left < self.span {
            self.region_x -= 1;
            self.left += 1;
        } else if self.up < self.span {
            self.region_z += 1;
            self.up += 1;
        } else if self.right < self.span {
            self.region_x += 1;
            self.right += 1;
        }
        Some(progress)
    }
}

impl Iterator for RegionIterator {
    type Item = ChunkCoord;
    fn next(&mut self) -> Option<ChunkCoord> {
        if !self.has_next {
            return None;
        }
        let coord = self.current.as_mut()?.next();
        while self.current.as_ref().is_some_and(|p| !p.has_next) {
            self.current = self.next_region(0);
        }
        if self.current.is_none() {
            self.has_next = false;
        }
        Some(coord)
    }
}

impl ChunkIterator for RegionIterator {
    fn total(&self) -> u64 {
        self.total
    }
    fn name(&self) -> String {
        pattern::REGION.into()
    }
}

struct RingSettings {
    split: bool,
    alternating: bool,
    width: i32,
    center_radius: i32,
}

fn ring_settings() -> &'static RingSettings {
    static SETTINGS: OnceLock<RingSettings> = OnceLock::new();
    SETTINGS.get_or_init(|| {
        let width = system_property("chunky.ringWidth")
            .and_then(|v| v.parse::<i32>().ok())
            .unwrap_or(64)
            .max(1);
        RingSettings {
            split: system_property("chunky.ringSplit").is_some_and(|v| v.eq_ignore_ascii_case("true")),
            alternating: system_property("chunky.ringAlternating")
                .is_some_and(|v| v.eq_ignore_ascii_case("true")),
            width,
            center_radius: (width - 1) / 2,
        }
    })
}

struct RingProgress {
    alternate: bool,
    inner: i32,
    outer: i32,
    length: i64,
    side: i64,
    first_side_chunks: i64,
    total: i64,
    current: i64,
    has_next: bool,
}

impl RingProgress {
    fn new(ring: i32, inner: i32, outer: i32, count: i64) -> Self {
        let settings = ring_settings();
        let length = i64::from(outer - inner);
        let side = 2 * i64::from(outer) + 1;
        let inner_side = 2 * i64::from(inner) + 1;
        let total = side * side - if inner < 0 { 0 } else { inner_side * inner_side };
        let current = count.min(total).max(0);
        Self {
            alternate: settings.alternating && ring % 2 == 1,
            inner,
            outer,
            length,
            side,
            first_side_chunks: side * length,
            total,
            current,
            has_next: current < total,
        }
    }

    #[expect(clippy::cast_possible_truncation, reason = "offsets are bounded by the radius")]
    fn next(&mut self, center_x: i32, center_z: i32) -> ChunkCoord {
        let split = ring_settings().split;
        let (dx, dz) = if self.inner < 0 {
            (
                (self.current % self.side) as i32 - self.outer,
                (self.current / self.side) as i32 - self.outer,
            )
        } else {
            let mirrored = if split { self.current % 2 != 0 } else { self.current >= self.total / 2 };
            let step = if split {
                self.current / 2
            } else if mirrored {
                self.current - self.total / 2
            } else {
                self.current
            };
            let sign = if mirrored { -1 } else { 1 };
            if step < self.first_side_chunks {
                (
                    sign * ((step / self.length) as i32 - self.outer),
                    sign * (-self.inner - 1 - (step % self.length) as i32),
                )
            } else {
                let turn = step - self.first_side_chunks;
                (
                    sign * (self.inner + 1 + (turn % self.length) as i32),
                    sign * ((turn / self.length) as i32 - self.inner),
                )
            }
        };
        self.current += 1;
        if self.current >= self.total {
            self.has_next = false;
        }
        if self.alternate {
            ChunkCoord::new(center_x + dz, center_z + dx)
        } else {
            ChunkCoord::new(center_x + dx, center_z + dz)
        }
    }
}

pub struct RingIterator {
    center_x: i32,
    center_z: i32,
    radius: i32,
    total: u64,
    current: Option<RingProgress>,
    ring: i32,
    has_next: bool,
}

impl RingIterator {
    #[expect(clippy::cast_possible_truncation, clippy::cast_possible_wrap, clippy::cast_precision_loss, reason = "Java long math")]
    pub fn new(selection: &Selection, count: u64) -> Self {
        let mut it = Self {
            center_x: selection.center_chunk_x,
            center_z: selection.center_chunk_z,
            radius: selection.radius_chunks_x,
            total: square_total(selection.diameter_chunks_x),
            current: None,
            ring: 0,
            has_next: true,
        };
        if count == 0 {
            it.current = it.next_ring(0);
            return it;
        }
        let settings = ring_settings();
        let skip = count.min(it.total) as i64;
        let completed = ((skip as f64).sqrt() as i64 - 1) / 2;
        let center_radius = i64::from(settings.center_radius);
        it.ring = if completed < center_radius {
            0
        } else {
            ((completed - center_radius) / i64::from(settings.width)) as i32 + 1
        };
        let skip_edge = center_radius + (i64::from(it.ring) - 1) * i64::from(settings.width);
        let skip_chunks = if it.ring == 0 { 0 } else { (2 * skip_edge + 1) * (2 * skip_edge + 1) };
        it.current = it.next_ring(skip - skip_chunks);
        if it.current.as_ref().is_none_or(|p| !p.has_next) {
            it.has_next = false;
        }
        it
    }

    fn next_ring(&mut self, count: i64) -> Option<RingProgress> {
        let settings = ring_settings();
        let inner = if self.ring == 0 {
            -1
        } else {
            settings.center_radius + (self.ring - 1) * settings.width
        };
        if inner >= self.radius {
            return None;
        }
        let outer = (settings.center_radius + self.ring * settings.width).min(self.radius);
        let progress = RingProgress::new(self.ring, inner, outer, count);
        self.ring += 1;
        Some(progress)
    }
}

impl Iterator for RingIterator {
    type Item = ChunkCoord;
    fn next(&mut self) -> Option<ChunkCoord> {
        if !self.has_next {
            return None;
        }
        let (cx, cz) = (self.center_x, self.center_z);
        let coord = self.current.as_mut()?.next(cx, cz);
        while self.current.as_ref().is_some_and(|p| !p.has_next) {
            self.current = self.next_ring(0);
        }
        if self.current.is_none() {
            self.has_next = false;
        }
        Some(coord)
    }
}

impl ChunkIterator for RingIterator {
    fn total(&self) -> u64 {
        self.total
    }
    fn name(&self) -> String {
        pattern::RING.into()
    }
}

const RIGHT: i32 = 0;
const DOWN: i32 = 1;
const LEFT: i32 = 2;
const UP: i32 = 3;

pub struct SpiralIterator {
    stop_x: i32,
    stop_z: i32,
    total: u64,
    x: i32,
    z: i32,
    span: i32,
    span_count: i32,
    span_progress: i32,
    direction: i32,
    has_next: bool,
}

impl SpiralIterator {
    #[expect(clippy::cast_possible_truncation, clippy::cast_possible_wrap, reason = "bounded by span")]
    pub fn new(selection: &Selection, count: u64) -> Self {
        let r = selection.radius_chunks_x;
        let mut it = Self {
            stop_x: selection.center_chunk_x + r,
            stop_z: selection.center_chunk_z + r,
            total: square_total(selection.diameter_chunks_x),
            x: selection.center_chunk_x,
            z: selection.center_chunk_z,
            span: 1,
            span_count: 0,
            span_progress: 0,
            direction: RIGHT,
            has_next: true,
        };
        if count == 0 {
            return it;
        }
        let diameter_finished = odd_diameter_finished(count);
        it.span = diameter_finished;
        it.span_count = 1;
        it.direction = DOWN;
        let radius_finished = diameter_finished / 2;
        it.x += radius_finished + 1;
        it.z += radius_finished;
        let mut perimeter = count as i64 - i64::from(diameter_finished) * i64::from(diameter_finished);
        // Walk the four sides of the next ring, as Chunky does: down, left, up, right.
        let steps: [(i32, i32, i32, bool); 4] = [(0, -1, LEFT, true), (-1, 0, UP, false), (0, 1, RIGHT, true), (1, 0, DOWN, false)];
        for (dx, dz, next_direction, grows) in steps {
            let spanned = i64::from(it.span).min(perimeter);
            it.x += dx * spanned as i32;
            it.z += dz * spanned as i32;
            if spanned == i64::from(it.span) {
                if grows {
                    it.span += 1;
                    it.span_count = 0;
                } else {
                    it.span_count = 1;
                }
                it.direction = next_direction;
            } else {
                it.span_progress += spanned as i32;
            }
            perimeter -= spanned;
        }
        if it.x > it.stop_x {
            it.has_next = false;
        }
        it
    }
}

impl Iterator for SpiralIterator {
    type Item = ChunkCoord;
    fn next(&mut self) -> Option<ChunkCoord> {
        if !self.has_next {
            return None;
        }
        let coord = ChunkCoord::new(self.x, self.z);
        if self.x == self.stop_x && self.z == self.stop_z {
            self.has_next = false;
        }
        if self.span_count == 2 {
            self.span_count = 0;
            self.span += 1;
        }
        match self.direction {
            RIGHT => self.x += 1,
            DOWN => self.z -= 1,
            LEFT => self.x -= 1,
            _ => self.z += 1,
        }
        self.span_progress += 1;
        if self.span_progress == self.span {
            self.span_progress = 0;
            self.span_count += 1;
            self.direction = if self.direction == UP { RIGHT } else { self.direction + 1 };
        }
        Some(coord)
    }
}

impl ChunkIterator for SpiralIterator {
    fn total(&self) -> u64 {
        self.total
    }
    fn name(&self) -> String {
        pattern::SPIRAL.into()
    }
}

pub struct StripIterator {
    min_x: i64,
    min_z: i64,
    size_x: i64,
    size_z: i64,
    total: i64,
    current: i64,
    width: i64,
}

impl StripIterator {
    pub fn new(selection: &Selection, count: u64) -> Self {
        static WIDTH: OnceLock<i64> = OnceLock::new();
        let width = *WIDTH.get_or_init(|| {
            system_property("chunky.stripWidth")
                .and_then(|v| v.parse::<i32>().ok())
                .unwrap_or(64)
                .max(1)
                .into()
        });
        let use_z = matches!(
            selection.shape.as_str(),
            shape_type::RECTANGLE | shape_type::ELLIPSE | shape_type::OVAL
        );
        let radius_z = if use_z { selection.radius_chunks_z } else { selection.radius_chunks_x };
        let size_x = i64::from(selection.diameter_chunks_x);
        let size_z = i64::from(if use_z { selection.diameter_chunks_z } else { selection.diameter_chunks_x });
        Self {
            min_x: i64::from(selection.center_chunk_x - selection.radius_chunks_x),
            min_z: i64::from(selection.center_chunk_z - radius_z),
            size_x,
            size_z,
            total: size_x * size_z,
            current: i64::try_from(count).unwrap_or(i64::MAX),
            width,
        }
    }
}

impl Iterator for StripIterator {
    type Item = ChunkCoord;
    #[expect(clippy::cast_possible_truncation, reason = "coordinates fit in i32")]
    fn next(&mut self) -> Option<ChunkCoord> {
        if self.current >= self.total {
            return None;
        }
        let strip_size = self.width * self.size_z;
        let strip_x = self.current / strip_size * self.width;
        let offset = self.current % strip_size;
        let current_width = self.width.min(self.size_x - strip_x);
        self.current += 1;
        Some(ChunkCoord::new(
            (self.min_x + strip_x + offset % current_width) as i32,
            (self.min_z + offset / current_width) as i32,
        ))
    }
}

impl ChunkIterator for StripIterator {
    fn total(&self) -> u64 {
        u64::try_from(self.total).unwrap_or(0)
    }
    fn name(&self) -> String {
        pattern::STRIP.into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::selection::SelectionBuilder;

    type Factory = fn(&Selection, u64) -> Box<dyn ChunkIterator>;

    const FACTORIES: [(&str, Factory); 6] = [
        ("concentric", |s, c| Box::new(ConcentricIterator::new(s, c))),
        ("loop", |s, c| Box::new(Loop2Iterator::new(s, c))),
        ("spiral", |s, c| Box::new(SpiralIterator::new(s, c))),
        ("region", |s, c| Box::new(RegionIterator::new(s, c))),
        ("strip", |s, c| Box::new(StripIterator::new(s, c))),
        ("ring", |s, c| Box::new(RingIterator::new(s, c))),
    ];

    fn selection(x: f64, z: f64, rx: f64, rz: f64) -> Selection {
        let mut builder = SelectionBuilder::new("world");
        builder.center(x, z);
        builder.radius_x = rx;
        builder.radius_z = rz;
        builder.build()
    }

    #[test]
    fn hilbert_matches_chunky_table() {
        let table = include_str!("../tests/hilbert_table.txt");
        for (i, line) in table.lines().enumerate() {
            let mut parts = line.split(' ').map(|p| p.parse::<i32>().unwrap());
            let expected = ChunkCoord::new(parts.next().unwrap(), parts.next().unwrap());
            assert_eq!(hilbert_offsets()[i], expected, "offset {i}");
        }
    }

    // Ported from Chunky's BoundaryTest.
    #[test]
    fn boundaries_agree() {
        let s = selection(-25.0, 25.0, 50.0, 50.0);
        let mut ends = Vec::new();
        for (name, factory) in FACTORIES {
            let mut coords: Vec<_> = factory(&s, 0).collect();
            coords.sort();
            ends.push((name, coords[0], coords[coords.len() - 1]));
        }
        for window in ends.windows(2) {
            assert_eq!(window[0].1, window[1].1, "{} vs {}", window[0].0, window[1].0);
            assert_eq!(window[0].2, window[1].2, "{} vs {}", window[0].0, window[1].0);
        }
    }

    // Ported from Chunky's ConstructorTest: resuming at i matches skipping i chunks.
    fn check_continuation(s: &Selection, factory: Factory) {
        let iterator = factory(s, 0);
        let total = iterator.total();
        let chunks: Vec<_> = iterator.collect();
        for i in 0..total {
            let resumed = factory(s, i);
            assert_eq!(resumed.total(), total);
            let rest: Vec<_> = resumed.collect();
            assert_eq!(rest.as_slice(), &chunks[usize::try_from(i).unwrap()..], "resume at {i}");
        }
    }

    #[test]
    fn continuation_matches() {
        let s = selection(-25.0, 25.0, 50.0, 500.0);
        for (_, factory) in FACTORIES {
            check_continuation(&s, factory);
        }
        let rectangle = selection(-25.0, 25.0, 50.0, 100.0);
        check_continuation(&rectangle, FACTORIES[1].1);
    }

    #[test]
    fn continuation_large_region_and_ring() {
        let s = selection(100.0, -300.0, 2000.0, 2000.0);
        for (name, factory) in FACTORIES {
            if name != "region" && name != "ring" {
                continue;
            }
            let chunks: Vec<_> = factory(&s, 0).collect();
            for i in (0..chunks.len()).step_by(997) {
                let rest: Vec<_> = factory(&s, i as u64).collect();
                assert_eq!(rest.as_slice(), &chunks[i..], "{name} resume at {i}");
            }
        }
    }

    // Ported from Chunky's TotalTest.
    #[test]
    fn totals_agree() {
        for r in 0..50 {
            let s = selection(-25.0, 25.0, f64::from(r), f64::from(r));
            let totals: Vec<_> = FACTORIES.iter().map(|(_, f)| f(&s, 0).total()).collect();
            assert!(totals.windows(2).all(|w| w[0] == w[1]), "radius {r}: {totals:?}");
            let counts: Vec<_> = FACTORIES.iter().map(|(_, f)| f(&s, 0).count() as u64).collect();
            assert!(counts.iter().all(|&c| c == totals[0]), "radius {r}: {counts:?}");
        }
        for x in (-24..=0).rev() {
            for z in 0..25 {
                let s = selection(f64::from(x), f64::from(z), 50.0, 50.0);
                let totals: Vec<_> = FACTORIES.iter().map(|(_, f)| f(&s, 0).total()).collect();
                assert!(totals.windows(2).all(|w| w[0] == w[1]));
            }
        }
    }

    #[test]
    fn csv_parse_skips_bad_lines() {
        let chunks = CsvIterator::parse("1,2\nbad\n3\n-4,5,extra\n");
        assert_eq!(chunks, [ChunkCoord::new(1, 2), ChunkCoord::new(-4, 5)]);
    }
}
