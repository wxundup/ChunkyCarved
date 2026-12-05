//! Tracks when chunks were last near a player or generated, per region.
//!
//! Chunky reads chunk timestamps from region file headers. The Wasm sandbox can't open world
//! files, so this index stands in: `unmodified=<time>` compares against it, and outside trims use
//! it to find regions far from the selection. Chunks never seen since tracking began count as
//! last modified at the `since` time.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Mutex;

use pumpkin_plugin_api_v0_2::Server;

use crate::chunky::now_millis;
use crate::config::data_path;

type Region = Box<[u32; 1024]>;

#[derive(Default)]
struct WorldActivity {
    since: i64,
    regions: HashMap<(i32, i32), Region>,
    dirty: HashSet<(i32, i32)>,
    loaded: bool,
}

static ACTIVITY: Mutex<Option<HashMap<String, WorldActivity>>> = Mutex::new(None);

fn now_seconds() -> i64 {
    now_millis() / 1000
}

fn world_dir(world: &str) -> PathBuf {
    data_path(&format!("activity/{}", world.replace(':', "/")))
}

fn with_world<R>(world: &str, f: impl FnOnce(&mut WorldActivity) -> R) -> R {
    let mut guard = ACTIVITY.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let worlds = guard.get_or_insert_with(HashMap::new);
    let activity = worlds.entry(world.to_string()).or_default();
    if !activity.loaded {
        load(world, activity);
    }
    f(activity)
}

fn load(world: &str, activity: &mut WorldActivity) {
    activity.loaded = true;
    let dir = world_dir(world);
    let since_path = dir.join("since");
    activity.since = std::fs::read_to_string(&since_path)
        .ok()
        .and_then(|s| s.trim().parse().ok())
        .unwrap_or_else(|| {
            let now = now_seconds();
            let _ = std::fs::create_dir_all(&dir);
            if let Err(error) = std::fs::write(&since_path, now.to_string()) {
                tracing::error!("Could not write {}: {error}", since_path.display());
            }
            now
        });
    let Ok(entries) = std::fs::read_dir(&dir) else { return };
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        let Some(key) = parse_region_name(&name) else { continue };
        let Ok(bytes) = std::fs::read(entry.path()) else { continue };
        if bytes.len() != 4096 {
            continue;
        }
        let mut region: Region = Box::new([0; 1024]);
        for (slot, chunk) in region.iter_mut().zip(bytes.chunks_exact(4)) {
            *slot = u32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]);
        }
        activity.regions.insert(key, region);
    }
}

/// `r.<x>.<z>.dat`
fn parse_region_name(name: &str) -> Option<(i32, i32)> {
    let mut parts = name.strip_prefix("r.")?.strip_suffix(".dat")?.split('.');
    let x = parts.next()?.parse().ok()?;
    let z = parts.next()?.parse().ok()?;
    parts.next().is_none().then_some((x, z))
}

fn set(activity: &mut WorldActivity, x: i32, z: i32, time: u32) {
    let key = (x >> 5, z >> 5);
    let region = activity.regions.entry(key).or_insert_with(|| Box::new([0; 1024]));
    region[usize::try_from((x & 31) + (z & 31) * 32).unwrap_or(0)] = time;
    activity.dirty.insert(key);
}

fn now_u32() -> u32 {
    u32::try_from(now_seconds()).unwrap_or(u32::MAX)
}

/// Records that a chunk was just generated or loaded by a task.
pub fn mark(world: &str, x: i32, z: i32) {
    let time = now_u32();
    with_world(world, |activity| set(activity, x, z, time));
}

/// Forgets a deleted chunk so it doesn't keep its region listed.
pub fn forget(world: &str, x: i32, z: i32) {
    with_world(world, |activity| {
        let key = (x >> 5, z >> 5);
        if let Some(region) = activity.regions.get_mut(&key) {
            region[usize::try_from((x & 31) + (z & 31) * 32).unwrap_or(0)] = 0;
            activity.dirty.insert(key);
        }
    });
}

/// Unix seconds of the chunk's last known activity, or when tracking began.
pub fn last_modified(world: &str, x: i32, z: i32) -> i64 {
    with_world(world, |activity| {
        let tracked = activity
            .regions
            .get(&(x >> 5, z >> 5))
            .map_or(0, |region| region[usize::try_from((x & 31) + (z & 31) * 32).unwrap_or(0)]);
        if tracked == 0 { activity.since } else { i64::from(tracked) }
    })
}

/// Regions with at least one tracked chunk.
pub fn known_regions(world: &str) -> Vec<(i32, i32)> {
    with_world(world, |activity| {
        let mut regions: Vec<_> = activity
            .regions
            .iter()
            .filter(|(_, region)| region.iter().any(|&t| t != 0))
            .map(|(key, _)| *key)
            .collect();
        regions.sort_unstable();
        regions
    })
}

/// Marks every chunk inside each player's view distance; runs every 30 seconds.
pub fn tick(server: &Server) {
    let view = i32::from(server.get_view_distance());
    let time = now_u32();
    for player in server.get_all_players() {
        let world = player.get_world().get_dimension();
        let (x, _, z) = player.get_position();
        #[expect(clippy::cast_possible_truncation, reason = "block coordinates fit in i32")]
        let (cx, cz) = ((x.floor() as i32) >> 4, (z.floor() as i32) >> 4);
        with_world(&world, |activity| {
            for dx in -view..=view {
                for dz in -view..=view {
                    set(activity, cx + dx, cz + dz, time);
                }
            }
        });
    }
    save();
}

/// Writes changed regions to disk.
pub fn save() {
    let mut guard = ACTIVITY.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let Some(worlds) = guard.as_mut() else { return };
    for (world, activity) in worlds.iter_mut() {
        if activity.dirty.is_empty() {
            continue;
        }
        let dir = world_dir(world);
        let _ = std::fs::create_dir_all(&dir);
        for key in std::mem::take(&mut activity.dirty) {
            let Some(region) = activity.regions.get(&key) else { continue };
            let path = dir.join(format!("r.{}.{}.dat", key.0, key.1));
            let result = if region.iter().all(|&t| t == 0) {
                std::fs::remove_file(&path).or_else(|e| if e.kind() == std::io::ErrorKind::NotFound { Ok(()) } else { Err(e) })
            } else {
                let bytes: Vec<u8> = region.iter().flat_map(|t| t.to_le_bytes()).collect();
                std::fs::write(&path, bytes)
            };
            if let Err(error) = result {
                tracing::error!("Could not save {}: {error}", path.display());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn region_names() {
        assert_eq!(parse_region_name("r.-1.2.dat"), Some((-1, 2)));
        assert_eq!(parse_region_name("r.1.2.mca"), None);
        assert_eq!(parse_region_name("since"), None);
    }

    #[test]
    fn tracks_and_forgets_chunks() {
        let dir = std::env::temp_dir().join(format!("chunky-carved-activity-{}", std::process::id()));
        crate::config::set_data_dir(dir.to_str().unwrap());
        let since = last_modified("test", 40, -3);
        assert!(since > 0);
        mark("test", 40, -3);
        assert!(last_modified("test", 40, -3) >= since);
        assert_eq!(known_regions("test"), vec![(1, -1)]);
        save();
        assert!(dir.join("activity/test/r.1.-1.dat").exists());
        forget("test", 40, -3);
        assert!(known_regions("test").is_empty());
        save();
        assert!(!dir.join("activity/test/r.1.-1.dat").exists());
        let _ = std::fs::remove_dir_all(dir);
    }
}
