//! Port of `TrimCommand`'s deletion task, using Pumpkin's chunk API instead of region files.

use std::collections::HashSet;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use futures::stream::{FuturesUnordered, StreamExt};
use pumpkin_plugin_api_v0_2::{Server, World};

use crate::chunky::{self, Target, now_millis};
use crate::generation::{generated_in_region, report_regions};
use crate::selection::Selection;
use crate::shape::Shape;
use crate::sleep::sleep_millis;
use crate::trim_filter::{TrimChunk, TrimFilter};
use crate::{activity, input};

/// Empty rings of regions an outside trim scans past the selection before it stops looking.
const EMPTY_RINGS: i32 = 8;

pub struct Trim {
    pub selection: Selection,
    pub inside: bool,
    pub filters: Vec<TrimFilter>,
    pub target: Target,
}

/// Runs a confirmed trim on the scheduler.
pub fn spawn(trim: Trim) {
    crate::rt::spawn(move |server| run(trim, server));
}

async fn run(trim: Trim, server: std::rc::Rc<Server>) {
    let selection = &trim.selection;
    let world_name = selection.world.clone();
    trim.target.send(
        &server,
        "format_start",
        true,
        &args![
            world_name,
            crate::translator::translate(&format!("shape_{}", selection.shape), &[]),
            input::number(selection.center_x),
            input::number(selection.center_z),
            input::radius(selection)
        ],
    );
    let cancelled = Arc::new(AtomicBool::new(false));
    chunky::with(|c| c.trim_tasks.entry(world_name.clone()).or_default().push(cancelled.clone()));
    let start_time = now_millis();
    let mut deleted = 0_u64;
    if let Some(world) = server.get_world_by_name(&world_name) {
        let shape = Shape::new(selection, true);
        let regions = if trim.inside { inside_regions(selection) } else { Vec::new() };
        let total = if trim.inside { regions.len() } else { 0 };
        let mut update_time = start_time;
        if trim.inside {
            for (finished, region) in regions.into_iter().enumerate() {
                if cancelled.load(Ordering::Relaxed) {
                    break;
                }
                deleted += trim_region(&world, &world_name, region, &shape, &trim, &cancelled).await;
                if !cancelled.load(Ordering::Relaxed) {
                    report_regions(&world_name, finished + 1, total, &mut update_time);
                }
            }
        } else {
            deleted = trim_outside(&world, &world_name, &shape, &trim, &cancelled, &mut update_time).await;
        }
        activity::save();
    }
    chunky::with(|c| {
        if let Some(flags) = c.trim_tasks.get_mut(&world_name) {
            flags.retain(|flag| !Arc::ptr_eq(flag, &cancelled));
            if flags.is_empty() {
                c.trim_tasks.remove(&world_name);
            }
        }
        c.region_cache.clear(&world_name);
    });
    #[expect(clippy::cast_precision_loss, reason = "seconds for display")]
    let seconds = f64::from((now_millis() - start_time) as f32 / 1e3_f32);
    trim.target.send(&server, "task_trim", true, &args![deleted, world_name, input::fixed(seconds, 3)]);
}

/// Every region the selection's bounding box touches.
fn inside_regions(selection: &Selection) -> Vec<(i32, i32)> {
    let min_x = (selection.center_chunk_x - selection.radius_chunks_x) >> 5;
    let max_x = (selection.center_chunk_x + selection.radius_chunks_x) >> 5;
    let min_z = (selection.center_chunk_z - selection.radius_chunks_z) >> 5;
    let max_z = (selection.center_chunk_z + selection.radius_chunks_z) >> 5;
    (min_x..=max_x).flat_map(|x| (min_z..=max_z).map(move |z| (x, z))).collect()
}

/// Finds and trims regions outside the selection. Pumpkin gives plugins no list of region
/// files, so regions come from the activity index plus rings scanned outward from the selection
/// center and world spawn until `EMPTY_RINGS` rings beyond the selection hold no chunks.
async fn trim_outside(
    world: &World,
    world_name: &str,
    shape: &Shape,
    trim: &Trim,
    cancelled: &AtomicBool,
    update_time: &mut i64,
) -> u64 {
    let selection = &trim.selection;
    let border = world.get_world_border();
    #[expect(clippy::cast_possible_truncation, reason = "border radius in regions")]
    let border_regions = ((border.get_diameter() / 2.0) / 512.0).ceil().min(f64::from(60_000)) as i32 + 1;
    let spawn = world.get_spawn_location().pos;
    let selection_center = (selection.center_region_x, selection.center_region_z);
    let selection_reach = selection.radius_regions_x.max(selection.radius_regions_z);
    let mut done: HashSet<(i32, i32)> = HashSet::new();
    let mut deleted = 0;
    let mut finished = 0;
    let known = activity::known_regions(world_name);
    let total = known.len();
    for region in known {
        if cancelled.load(Ordering::Relaxed) {
            return deleted;
        }
        if done.insert(region) {
            deleted += trim_region(world, world_name, region, shape, trim, cancelled).await;
        }
        finished += 1;
        report_regions(world_name, finished, total.max(finished), update_time);
    }
    for (center, reach) in [(selection_center, selection_reach), ((spawn.x >> 9, spawn.z >> 9), 0)] {
        let mut empty = 0;
        let mut ring = 0;
        while empty < EMPTY_RINGS && ring <= border_regions {
            let mut found = false;
            for region in ring_regions(center, ring) {
                if cancelled.load(Ordering::Relaxed) {
                    return deleted;
                }
                if !done.insert(region) {
                    continue;
                }
                let generated = generated_in_region(world, region.0, region.1).await;
                if generated.iter().any(|&g| g) {
                    found = true;
                    deleted += trim_chunks(world, world_name, region, &generated, shape, trim, cancelled).await;
                }
            }
            empty = if found || ring <= reach { 0 } else { empty + 1 };
            ring += 1;
        }
    }
    deleted
}

/// The regions on the square ring `distance` away from `center`.
fn ring_regions(center: (i32, i32), distance: i32) -> Vec<(i32, i32)> {
    if distance == 0 {
        return vec![center];
    }
    let mut regions = Vec::with_capacity(usize::try_from(8 * distance).unwrap_or(0));
    for offset in -distance..=distance {
        regions.push((center.0 + offset, center.1 - distance));
        regions.push((center.0 + offset, center.1 + distance));
    }
    for offset in -distance + 1..distance {
        regions.push((center.0 - distance, center.1 + offset));
        regions.push((center.0 + distance, center.1 + offset));
    }
    regions
}

async fn trim_region(
    world: &World,
    world_name: &str,
    region: (i32, i32),
    shape: &Shape,
    trim: &Trim,
    cancelled: &AtomicBool,
) -> u64 {
    let generated = generated_in_region(world, region.0, region.1).await;
    trim_chunks(world, world_name, region, &generated, shape, trim, cancelled).await
}

/// Deletes the region's chunks that are on the trimmed side and pass every filter.
async fn trim_chunks(
    world: &World,
    world_name: &str,
    region: (i32, i32),
    generated: &[bool],
    shape: &Shape,
    trim: &Trim,
    cancelled: &AtomicBool,
) -> u64 {
    let mut candidates = Vec::new();
    for index in 0..1024_i32 {
        if !generated[usize::try_from(index).unwrap_or(0)] {
            continue;
        }
        let (x, z) = ((region.0 << 5) + (index % 32), (region.1 << 5) + (index / 32));
        if trim.inside == shape.is_bounding(f64::from((x << 4) + 8), f64::from((z << 4) + 8)) {
            candidates.push((x, z));
        }
    }
    if candidates.is_empty() {
        return 0;
    }
    if !trim.filters.is_empty() {
        let reads_data = trim.filters.iter().any(TrimFilter::reads_chunk_data);
        let inhabited = if reads_data { inhabited_times(world, &candidates).await } else { Vec::new() };
        candidates = candidates
            .into_iter()
            .enumerate()
            .filter(|(i, (x, z))| {
                let chunk = TrimChunk {
                    inhabited_time: inhabited.get(*i).copied().flatten().unwrap_or(0),
                    exists: !reads_data || inhabited.get(*i).copied().flatten().is_some(),
                    last_modified: activity::last_modified(world_name, *x, *z),
                };
                trim.filters.iter().all(|filter| filter.test(&chunk))
            })
            .map(|(_, chunk)| chunk)
            .collect();
        if reads_data {
            wait_for_unload(world, &candidates).await;
        }
    }
    // Reading inhabited times can take seconds; a cancel during it stops this region too.
    if cancelled.load(Ordering::Relaxed) {
        return 0;
    }
    let mut deletions: FuturesUnordered<_> = FuturesUnordered::new();
    let mut deleted = 0;
    let mut pending = candidates.into_iter();
    loop {
        while deletions.len() < 64 {
            let Some((x, z)) = pending.next() else { break };
            deletions.push(async move { (x, z, world.delete_chunk(x, z).await) });
        }
        let Some((x, z, removed)) = deletions.next().await else { break };
        if removed {
            deleted += 1;
            activity::forget(world_name, x, z);
        }
    }
    deleted
}

/// Reads each chunk's inhabited time without generating anything.
async fn inhabited_times(world: &World, chunks: &[(i32, i32)]) -> Vec<Option<i64>> {
    let mut times = vec![None; chunks.len()];
    let mut reads = FuturesUnordered::new();
    let mut next = 0;
    while next < chunks.len() || !reads.is_empty() {
        while next < chunks.len() && reads.len() < 64 {
            let (index, (x, z)) = (next, chunks[next]);
            reads.push(async move {
                let time = world.load_chunk(x, z, false).await.map(|chunk| chunk.get_inhabited_time());
                (index, time)
            });
            next += 1;
        }
        if let Some((index, time)) = reads.next().await {
            times[index] = time;
        }
    }
    times
}

/// Reading a chunk loads it, and a loaded chunk can't be deleted; give the server time to unload.
async fn wait_for_unload(world: &World, chunks: &[(i32, i32)]) {
    for _ in 0..100 {
        if !chunks.iter().any(|&(x, z)| world.is_chunk_loaded(x, z)) {
            return;
        }
        sleep_millis(100).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rings_cover_each_region_once() {
        let mut seen = HashSet::new();
        for distance in 0..5 {
            for region in ring_regions((3, -2), distance) {
                assert!(seen.insert(region), "{region:?} twice");
            }
        }
        assert_eq!(seen.len(), 81);
        assert!(seen.contains(&(7, 2)) && seen.contains(&(-1, -6)));
    }

    #[test]
    fn inside_regions_cover_bounds() {
        let mut builder = crate::selection::SelectionBuilder::new("world");
        builder.center(0.0, 0.0);
        builder.radius(600.0);
        let regions = inside_regions(&builder.build());
        assert_eq!(regions.len(), 16);
        assert!(regions.contains(&(-2, -2)) && regions.contains(&(1, 1)));
    }
}
