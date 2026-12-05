//! Port of Chunky's `GenerationMap` for `/chunky debug map`.
//!
//! Pumpkin only says whether a chunk exists, so every chunk is either full or missing; the
//! unfinished, incomplete and invalid counts stay at zero.

use pumpkin_plugin_api_v0_2::World;

use crate::generation::generated_in_region;
use crate::selection::Selection;
use crate::shape::Shape;

pub const FULL: usize = 0;
pub const UNFINISHED: usize = 1;
pub const MISSING: usize = 2;
pub const INCOMPLETE: usize = 3;
pub const INVALID: usize = 4;
const OUTSIDE: u8 = 5;
const COLORS: [u32; 6] = [0x7F_B2_38, 0x4F_8F_E0, 0x00_00_00, 0xE5_E5_33, 0xE0_3C_3C, 0xFF_FF_FF];
const MAX_SIZE: i32 = 4096;

pub struct GenerationMap {
    shape: Shape,
    min_chunk_x: i32,
    min_chunk_z: i32,
    chunks_x: i32,
    chunks_z: i32,
    scale: i32,
    width: i32,
    height: i32,
    pixels: Vec<u8>,
    pub counts: [u64; 5],
}

impl GenerationMap {
    pub fn new(selection: &Selection) -> Self {
        let chunks_x = 2 * selection.radius_chunks_x + 1;
        let chunks_z = 2 * selection.radius_chunks_z + 1;
        let scale = ceil_div(chunks_x.max(chunks_z), MAX_SIZE);
        let width = ceil_div(chunks_x, scale);
        let height = ceil_div(chunks_z, scale);
        Self {
            shape: Shape::new(selection, true),
            min_chunk_x: selection.center_chunk_x - selection.radius_chunks_x,
            min_chunk_z: selection.center_chunk_z - selection.radius_chunks_z,
            chunks_x,
            chunks_z,
            scale,
            width,
            height,
            pixels: vec![MISSING as u8; usize::try_from(width * height).unwrap_or(0)],
            counts: [0; 5],
        }
    }

    pub fn is_exact(&self) -> bool {
        self.scale == 1
    }

    /// Checks every chunk at scale 1; past 4096 chunks across, one chunk per pixel stands in for
    /// the rest, since Pumpkin has no region file list to read.
    pub async fn scan(&mut self, world: &World) {
        if self.is_exact() {
            let (min_rx, min_rz) = (self.min_chunk_x >> 5, self.min_chunk_z >> 5);
            let max_rx = (self.min_chunk_x + self.chunks_x - 1) >> 5;
            let max_rz = (self.min_chunk_z + self.chunks_z - 1) >> 5;
            for rx in min_rx..=max_rx {
                for rz in min_rz..=max_rz {
                    let generated = generated_in_region(world, rx, rz).await;
                    for (i, present) in (0_i32..).zip(generated) {
                        if present {
                            self.record((rx << 5) + (i & 31), (rz << 5) + (i >> 5));
                        }
                    }
                }
            }
        } else {
            for pixel_z in 0..self.height {
                for pixel_x in 0..self.width {
                    let (x, z) = self.pixel_chunk(pixel_x, pixel_z);
                    if world.is_chunk_generated(x, z).await {
                        self.record(x, z);
                    }
                }
            }
        }
        self.count_missing();
    }

    fn record(&mut self, x: i32, z: i32) {
        let (offset_x, offset_z) = (x - self.min_chunk_x, z - self.min_chunk_z);
        if offset_x < 0 || offset_z < 0 || offset_x >= self.chunks_x || offset_z >= self.chunks_z {
            return;
        }
        let pixel = self.index(offset_x / self.scale, offset_z / self.scale);
        self.pixels[pixel] = FULL as u8;
        if self.shape.is_bounding(f64::from((x << 4) + 8), f64::from((z << 4) + 8)) {
            self.counts[FULL] += self.covered(offset_x / self.scale, offset_z / self.scale);
        }
    }

    fn count_missing(&mut self) {
        for pixel_z in 0..self.height {
            for pixel_x in 0..self.width {
                if self.pixels[self.index(pixel_x, pixel_z)] == MISSING as u8 && self.is_inside(pixel_x, pixel_z) {
                    self.counts[MISSING] += self.covered(pixel_x, pixel_z);
                }
            }
        }
    }

    /// Chunks a pixel stands for: one when exact, the whole block of chunks when sampled.
    fn covered(&self, pixel_x: i32, pixel_z: i32) -> u64 {
        if self.is_exact() {
            return 1;
        }
        let x = self.scale.min(self.chunks_x - pixel_x * self.scale);
        let z = self.scale.min(self.chunks_z - pixel_z * self.scale);
        u64::try_from(x * z).unwrap_or(0)
    }

    fn index(&self, pixel_x: i32, pixel_z: i32) -> usize {
        usize::try_from(pixel_z * self.width + pixel_x).unwrap_or(0)
    }

    fn pixel_chunk(&self, pixel_x: i32, pixel_z: i32) -> (i32, i32) {
        (
            self.min_chunk_x + pixel_x * self.scale + self.scale.min(self.chunks_x - pixel_x * self.scale) / 2,
            self.min_chunk_z + pixel_z * self.scale + self.scale.min(self.chunks_z - pixel_z * self.scale) / 2,
        )
    }

    fn is_inside(&self, pixel_x: i32, pixel_z: i32) -> bool {
        let (x, z) = self.pixel_chunk(pixel_x, pixel_z);
        self.shape.is_bounding(f64::from((x << 4) + 8), f64::from((z << 4) + 8))
    }

    /// A 4-bit indexed PNG with the outside colour transparent, like Chunky's `IndexColorModel`.
    pub fn encode(&self) -> Result<Vec<u8>, String> {
        let mut out = Vec::new();
        let (width, height) = (u32::try_from(self.width).unwrap_or(0), u32::try_from(self.height).unwrap_or(0));
        let mut encoder = png::Encoder::new(&mut out, width, height);
        encoder.set_color(png::ColorType::Indexed);
        encoder.set_depth(png::BitDepth::Four);
        encoder.set_palette(COLORS.iter().flat_map(|c| [(c >> 16) as u8, (c >> 8) as u8, *c as u8]).collect::<Vec<_>>());
        encoder.set_trns(vec![255, 255, 255, 255, 255, 0]);
        let mut writer = encoder.write_header().map_err(|e| e.to_string())?;
        let row_bytes = usize::try_from((self.width + 1) / 2).unwrap_or(0);
        let mut data = vec![0_u8; row_bytes * usize::try_from(self.height).unwrap_or(0)];
        for pixel_z in 0..self.height {
            for pixel_x in 0..self.width {
                let status = if self.is_inside(pixel_x, pixel_z) { self.pixels[self.index(pixel_x, pixel_z)] } else { OUTSIDE };
                let byte = usize::try_from(pixel_z).unwrap_or(0) * row_bytes + usize::try_from(pixel_x / 2).unwrap_or(0);
                data[byte] |= if pixel_x % 2 == 0 { status << 4 } else { status };
            }
        }
        writer.write_image_data(&data).map_err(|e| e.to_string())?;
        writer.finish().map_err(|e| e.to_string())?;
        Ok(out)
    }
}

fn ceil_div(a: i32, b: i32) -> i32 {
    (a + b - 1) / b
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_and_png() {
        let mut builder = crate::selection::SelectionBuilder::new("world");
        builder.center(0.0, 0.0);
        builder.radius(32.0);
        let selection = builder.build();
        let mut map = GenerationMap::new(&selection);
        assert!(map.is_exact());
        for x in -2..=2 {
            map.record(x, 0);
        }
        map.count_missing();
        assert_eq!(map.counts[FULL] + map.counts[MISSING], 25);
        assert_eq!(map.counts[FULL], 5);
        let png = map.encode().unwrap();
        assert_eq!(&png[1..4], b"PNG");
        let decoder = png::Decoder::new(std::io::Cursor::new(png));
        let reader = decoder.read_info().unwrap();
        assert_eq!((reader.info().width, reader.info().height), (5, 5));
    }
}
