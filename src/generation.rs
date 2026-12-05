//! Port of Chunky's `GenerationTask`: walks a selection and loads every chunk that isn't on disk.

use std::collections::VecDeque;
use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex, OnceLock};
use std::task::Poll;

use futures::stream::{FuturesUnordered, StreamExt};
use pumpkin_plugin_api_v0_2::{Server, World};

use crate::api::{self, ApiEvent, Reason};
use crate::chunky::{self, Target, now_millis, now_nanos};
use crate::config::system_property_int;
use crate::iterator::{self, ChunkIterator};
use crate::selection::{ChunkCoord, Selection};
use crate::shape::Shape;
use crate::sleep::sleep_nanos;
use crate::{activity, args, input};

fn sample_interval() -> f64 {
    1000.0 * f64::from(system_property_int("chunky.sampleInterval").unwrap_or(30).max(30))
}

fn auto_save_interval() -> i64 {
    1000 * i64::from(system_property_int("chunky.autoSaveInterval").unwrap_or(60).max(0))
}

/// Chunks loaded at once; Chunky's `MaxWorkingCount` without the Moonrise and C2ME probes.
pub fn max_working_count() -> usize {
    static COUNT: OnceLock<usize> = OnceLock::new();
    *COUNT.get_or_init(|| {
        system_property_int("chunky.maxWorkingCount")
            .map_or(64, |count| usize::try_from(count.max(1)).unwrap_or(1))
    })
}

#[derive(Clone, Debug, Default)]
pub struct Progress {
    pub world: String,
    pub chunk_count: u64,
    pub complete: bool,
    pub percent_complete: f32,
    pub hours: i64,
    pub minutes: i64,
    pub seconds: i64,
    pub rate: f64,
    pub chunk_x: i32,
    pub chunk_z: i32,
}

impl Progress {
    pub fn message(&self) -> (&'static str, Vec<String>) {
        let percent = input::fixed(f64::from(self.percent_complete), 2);
        if self.complete {
            (
                "task_done",
                args![
                    self.world,
                    self.chunk_count,
                    percent,
                    self.hours,
                    format!("{:02}", self.minutes),
                    format!("{:02}", self.seconds)
                ],
            )
        } else {
            (
                "task_update",
                args![
                    self.world,
                    self.chunk_count,
                    percent,
                    self.hours,
                    format!("{:02}", self.minutes),
                    format!("{:02}", self.seconds),
                    input::fixed(self.rate, 1),
                    self.chunk_x,
                    self.chunk_z
                ],
            )
        }
    }
}

pub struct GenerationTask {
    pub selection: Selection,
    pub shape: Shape,
    pub iterator: Box<dyn ChunkIterator + Send>,
    pub rate_limiter: crate::rate_limiter::RateLimiter,
    pub progress: Progress,
    pub owner: Option<String>,
    pub stopped: bool,
    pub cancelled: bool,
    continued: bool,
    finished_chunks: u64,
    start_time: i64,
    update_time: i64,
    prev_time: i64,
    samples: VecDeque<(i64, u64)>,
    last_auto_save: i64,
    auto_save_count: u64,
    auto_save_time: i64,
}

impl GenerationTask {
    pub fn new(selection: Selection) -> Self {
        Self::with_iterator(iterator::create(&selection, 0), selection)
    }

    /// A saved task picked up at `count` chunks and `time` milliseconds.
    pub fn resume(selection: Selection, count: u64, time: i64, cancelled: bool) -> Self {
        let mut task = Self::with_iterator(iterator::create(&selection, count), selection);
        task.finished_chunks = count;
        task.cancelled = cancelled;
        task.continued = true;
        task.prev_time = time;
        task
    }

    #[expect(clippy::cast_possible_truncation, reason = "the sample window fits in i64")]
    fn with_iterator(iterator: Box<dyn ChunkIterator + Send>, selection: Selection) -> Self {
        Self {
            shape: Shape::new(&selection, true),
            rate_limiter: crate::rate_limiter::RateLimiter::new(sample_interval() as i64, selection.rate_limit),
            progress: Progress { world: selection.world.clone(), ..Progress::default() },
            selection,
            iterator,
            owner: None,
            stopped: false,
            cancelled: false,
            continued: false,
            finished_chunks: 0,
            start_time: 0,
            update_time: 0,
            prev_time: 0,
            samples: VecDeque::new(),
            last_auto_save: 0,
            auto_save_count: 0,
            auto_save_time: 0,
        }
    }

    pub fn stop(&mut self, cancelled: bool) {
        self.stopped = true;
        self.cancelled = cancelled;
    }

    pub fn count(&self) -> u64 {
        self.finished_chunks
    }

    pub fn total_time(&self) -> i64 {
        self.prev_time + if self.start_time > 0 { now_millis() - self.start_time } else { 0 }
    }

    pub fn start_event(&self) -> ApiEvent {
        let s = &self.selection;
        ApiEvent::GenerationStart {
            world: s.world.clone(),
            shape: s.shape.clone(),
            center_x: s.center_x,
            center_z: s.center_z,
            radius_x: s.radius_x,
            radius_z: s.radius_z,
            pattern: self.iterator.name(),
            owner: self.owner.clone(),
            continued: self.continued,
        }
    }

    pub fn complete_event(&self, reason: Reason) -> ApiEvent {
        let s = &self.selection;
        ApiEvent::GenerationComplete {
            world: s.world.clone(),
            shape: s.shape.clone(),
            center_x: s.center_x,
            center_z: s.center_z,
            radius_x: s.radius_x,
            radius_z: s.radius_z,
            pattern: self.iterator.name(),
            owner: self.owner.clone(),
            chunks: if reason == Reason::Completed { self.iterator.total() } else { self.count() },
            time: self.total_time(),
            reason,
        }
    }

    /// Records a finished chunk and reports progress; port of `GenerationTask.update`.
    #[expect(clippy::cast_precision_loss, clippy::cast_possible_truncation, reason = "Chunky's float math")]
    fn update(&mut self, chunk: ChunkCoord, loaded: bool, server: &Server) -> Option<ApiEvent> {
        if self.stopped {
            return None;
        }
        self.finished_chunks += 1;
        let total = self.iterator.total();
        self.progress.chunk_count = self.finished_chunks;
        self.progress.percent_complete = 100.0 * self.progress.chunk_count as f32 / total as f32;
        let current_time = now_millis();
        let sample_interval = sample_interval();
        if loaded {
            chunky::with(|c| c.region_cache.world(&self.selection.world).set_generated(chunk.x, chunk.z));
            match self.samples.back_mut() {
                Some(bin) if ((current_time - bin.0) as f64) < sample_interval / 30.0 => bin.1 += 1,
                _ => {
                    self.samples.push_back((current_time, 1));
                    while self
                        .samples
                        .front()
                        .is_some_and(|oldest| (current_time - oldest.0) as f64 > sample_interval)
                    {
                        self.samples.pop_front();
                    }
                }
            }
        }
        let oldest_time = self.samples.front().map_or(current_time, |s| s.0);
        let chunks_left = total.saturating_sub(self.finished_chunks);
        let time_diff = (current_time - oldest_time) as f64 / 1e3;
        if chunks_left > 0 && time_diff < 1e-1 {
            return None;
        }
        let sample_count: u64 = self.samples.iter().map(|s| s.1).sum();
        let rate = if self.rate_limiter.limit() > 0 {
            self.rate_limiter.rate(current_time)
        } else if time_diff > 0.0 {
            sample_count as f64 / time_diff
        } else {
            0.0
        };
        if chunks_left > 0 && rate <= 0.0 {
            return None;
        }
        self.progress.rate = rate;
        let time = if chunks_left == 0 {
            self.progress.complete = true;
            (self.prev_time + (current_time - self.start_time)) / 1000
        } else {
            (chunks_left as f64 / rate) as i64
        };
        self.progress.hours = time / 3600;
        self.progress.minutes = (time - self.progress.hours * 3600) / 60;
        self.progress.seconds = time - self.progress.hours * 3600 - self.progress.minutes * 60;
        self.progress.chunk_x = chunk.x;
        self.progress.chunk_z = chunk.z;
        let p = &self.progress;
        let event = ApiEvent::GenerationProgress {
            world: p.world.clone(),
            chunks: p.chunk_count,
            complete: p.complete,
            progress: p.percent_complete,
            hours: p.hours,
            minutes: p.minutes,
            seconds: p.seconds,
            rate: p.rate,
            chunk_x: p.chunk_x,
            chunk_z: p.chunk_z,
        };
        let (key, message_args) = p.message();
        if p.complete {
            chunky::console(key, &message_args);
            if let Some(owner) = &self.owner {
                Target::Player(owner.clone()).send(server, key, true, &message_args);
            }
            return Some(event);
        }
        let (silent, update_interval) =
            chunky::with(|c| (c.config.silent, c.config.update_interval)).unwrap_or((false, 1));
        if (current_time - self.update_time) as f64 / 1e3 > f64::from(update_interval) {
            if !silent {
                chunky::console(key, &message_args);
            }
            self.update_time = current_time;
        }
        Some(event)
    }

    /// Saves progress every `chunky.autoSaveInterval` seconds, one interval behind like Chunky.
    fn auto_save(&mut self) -> Option<(u64, i64)> {
        let interval = auto_save_interval();
        let current_time = now_millis();
        if interval <= 0 || current_time - self.last_auto_save < interval {
            return None;
        }
        self.last_auto_save = current_time;
        let saved = (self.auto_save_count, self.auto_save_time);
        self.auto_save_count = self.finished_chunks;
        self.auto_save_time = self.total_time();
        Some(saved)
    }
}

pub type SharedTask = Arc<Mutex<GenerationTask>>;

pub fn lock(task: &SharedTask) -> std::sync::MutexGuard<'_, GenerationTask> {
    task.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Starts a task in the background so it outlives the command that started it.
pub fn spawn(task: SharedTask) {
    crate::rt::spawn(move |server| run(task, server));
}

/// Waits for either the next finished chunk or `nanos`, whichever comes first.
async fn next_or_sleep<S>(in_flight: &mut S, nanos: Option<u64>) -> Option<S::Item>
where
    S: futures::Stream + Unpin + futures::stream::FusedStream,
{
    let mut sleep: Pin<Box<dyn Future<Output = ()>>> = match nanos {
        Some(nanos) => Box::pin(sleep_nanos(nanos)),
        None => Box::pin(std::future::pending()),
    };
    std::future::poll_fn(|cx| {
        if let Poll::Ready(item) = in_flight.poll_next_unpin(cx) {
            if item.is_some() || nanos.is_none() {
                return Poll::Ready(item);
            }
        }
        if sleep.as_mut().poll(cx).is_ready() {
            return Poll::Ready(None);
        }
        Poll::Pending
    })
    .await
}

async fn load_chunk(world: &World, chunk: ChunkCoord, force: bool, window: i64) -> (ChunkCoord, i64, bool) {
    let generated = !force && world.is_chunk_generated(chunk.x, chunk.z).await;
    let loaded = generated || world.load_chunk(chunk.x, chunk.z, true).await.is_some();
    (chunk, window, loaded)
}

/// Runs a generation task to the end; port of `GenerationTask.run`.
pub async fn run(task: SharedTask, server: std::rc::Rc<Server>) {
    let (world_name, start_event, needs_scan) = {
        let t = lock(&task);
        (t.selection.world.clone(), t.start_event(), t.iterator.needs_world_scan())
    };
    api::broadcast(start_event).await;
    let world = server.get_world_by_name(&world_name);
    match (&world, needs_scan) {
        (None, _) => lock(&task).stop(false),
        (Some(world), true) => {
            let selection = lock(&task).selection.clone();
            match world_scan(world, &selection, &task).await {
                Some(chunks) => lock(&task).iterator.fill(chunks),
                None => {
                    let mut t = lock(&task);
                    if !t.stopped {
                        t.stop(true);
                    }
                }
            }
        }
        _ => {}
    }
    let max_working = max_working_count();
    let force = chunky::with(|c| c.config.force_load_existing_chunks).unwrap_or(false);
    {
        let mut t = lock(&task);
        t.start_time = now_millis();
        t.last_auto_save = t.start_time;
        t.auto_save_count = t.finished_chunks;
        t.auto_save_time = t.total_time();
    }
    let mut in_flight = FuturesUnordered::new();
    let mut skipped = 0u64;
    if let Some(world) = &world {
        loop {
            let next = {
                let mut t = lock(&task);
                if t.stopped { None } else { t.iterator.next() }
            };
            let Some(chunk) = next else { break };
            let skip = {
                let t = lock(&task);
                !t.shape.is_bounding(f64::from((chunk.x << 4) + 8), f64::from((chunk.z << 4) + 8))
                    || (!force
                        && chunky::with(|c| c.region_cache.world(&world_name).is_generated(chunk.x, chunk.z))
                            .unwrap_or(false))
            };
            if skip {
                let event = lock(&task).update(chunk, false, &server);
                emit_progress(event).await;
                skipped += 1;
                // Pumpkin admits one call per plugin; yield so commands answer during long skips.
                if skipped % 4096 == 0 {
                    crate::sleep::sleep_nanos(1).await;
                }
                continue;
            }
            while in_flight.len() >= max_working {
                if let Some(done) = in_flight.next().await {
                    finish_chunk(&task, &server, done).await;
                }
            }
            let window = loop {
                let delay = {
                    let mut t = lock(&task);
                    let working = i64::try_from(in_flight.len()).unwrap_or(i64::MAX);
                    let delay = t.rate_limiter.delay(now_millis(), now_nanos(), working);
                    if delay == 0 {
                        break t.rate_limiter.window();
                    }
                    delay
                };
                if let Some(done) = next_or_sleep(&mut in_flight, Some(u64::try_from(delay).unwrap_or(0))).await {
                    finish_chunk(&task, &server, done).await;
                }
            };
            in_flight.push(load_chunk(world, chunk, force, window));
            let save = lock(&task).auto_save();
            if let Some((count, time)) = save {
                let t = lock(&task);
                chunky::with(|c| c.task_loader.save_task_at(&t, count, time));
            }
            // Let finished chunks report without waiting for the working limit.
            while let Some(Some(done)) = futures::FutureExt::now_or_never(in_flight.next()) {
                finish_chunk(&task, &server, done).await;
            }
        }
    }
    while let Some(done) = next_or_sleep(&mut in_flight, None).await {
        finish_chunk(&task, &server, done).await;
    }
    let complete_event = {
        let mut t = lock(&task);
        let reason = if t.stopped {
            chunky::console("task_stopped", &args![world_name]);
            if t.cancelled { Reason::Cancelled } else { Reason::Paused }
        } else {
            t.cancelled = true;
            Reason::Completed
        };
        chunky::with(|c| {
            match c.generation_tasks.get(&world_name) {
                Some(running) if Arc::ptr_eq(running, &task) => {
                    c.task_loader.save_task(&t);
                    c.generation_tasks.remove(&world_name);
                }
                // A cancelled task finishing after a new one started must not overwrite its file.
                Some(_) => {}
                None => c.task_loader.save_task(&t),
            }
        });
        t.complete_event(reason)
    };
    api::broadcast(complete_event).await;
}

async fn finish_chunk(task: &SharedTask, server: &Server, (chunk, window, loaded): (ChunkCoord, i64, bool)) {
    let event = {
        let mut t = lock(task);
        t.rate_limiter.record(now_millis(), window);
        if loaded {
            activity::mark(&t.selection.world, chunk.x, chunk.z);
        }
        t.update(chunk, loaded, server)
    };
    emit_progress(event).await;
}

async fn emit_progress(event: Option<ApiEvent>) {
    if let Some(event) = event {
        api::broadcast(event).await;
    }
}

/// Finds generated chunks in the selection's bounds for the `world` pattern and saves them as csv.
async fn world_scan(world: &World, selection: &Selection, task: &SharedTask) -> Option<Vec<ChunkCoord>> {
    let min_x = selection.center_chunk_x - selection.radius_chunks_x;
    let min_z = selection.center_chunk_z - selection.radius_chunks_z;
    let max_x = selection.center_chunk_x + selection.radius_chunks_x;
    let max_z = selection.center_chunk_z + selection.radius_chunks_z;
    let regions: Vec<(i32, i32)> = (selection.center_region_x - selection.radius_regions_x
        ..=selection.center_region_x + selection.radius_regions_x)
        .flat_map(|x| {
            (selection.center_region_z - selection.radius_regions_z
                ..=selection.center_region_z + selection.radius_regions_z)
                .map(move |z| (x, z))
        })
        .collect();
    let total = regions.len();
    let mut update_time = now_millis();
    let mut chunks = Vec::new();
    let mut save = String::new();
    for (finished, (region_x, region_z)) in regions.into_iter().enumerate() {
        if chunky::with(|c| c.disabled).unwrap_or(true) || lock(task).stopped {
            return None;
        }
        let generated = generated_in_region(world, region_x, region_z).await;
        for offset in iterator::hilbert_offsets() {
            let chunk = ChunkCoord::new((region_x << 5) + offset.x, (region_z << 5) + offset.z);
            let index = usize::try_from(offset.x + offset.z * 32).unwrap_or(0);
            if generated[index] && (min_x..=max_x).contains(&chunk.x) && (min_z..=max_z).contains(&chunk.z) {
                chunks.push(chunk);
                save.push_str(&format!("{},{}\n", chunk.x, chunk.z));
            }
        }
        report_regions(&selection.world, finished + 1, total, &mut update_time);
    }
    let path = crate::config::data_path(&format!("{}.csv", iterator::world_file_name(&selection.world)));
    if let Err(error) = std::fs::write(&path, save) {
        tracing::error!("Could not save {}: {error}", path.display());
        return None;
    }
    Some(chunks)
}

/// Prints `task_trim_update` when the update interval has passed or the scan finished.
#[expect(clippy::cast_precision_loss, reason = "percentages")]
pub fn report_regions(world: &str, finished: usize, total: usize, update_time: &mut i64) {
    let (silent, interval) = chunky::with(|c| (c.config.silent, c.config.update_interval)).unwrap_or((false, 1));
    if silent {
        return;
    }
    let current_time = now_millis();
    if (current_time - *update_time) as f64 / 1e3 > f64::from(interval) || finished == total {
        let percent = 100.0_f32 * finished as f32 / total.max(1) as f32;
        chunky::console("task_trim_update", &args![world, finished, input::fixed(f64::from(percent), 2)]);
        *update_time = current_time;
    }
}

/// Which of a region's chunks are on disk, indexed `x + z * 32` within the region.
pub async fn generated_in_region(world: &World, region_x: i32, region_z: i32) -> Vec<bool> {
    static CALLS: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    // Host chunk checks finish without suspending; yield every 16 regions so commands answer during scans.
    if CALLS.fetch_add(1, std::sync::atomic::Ordering::Relaxed) % 16 == 15 {
        crate::sleep::sleep_nanos(1).await;
    }
    let mut generated = vec![false; 1024];
    let mut probes = FuturesUnordered::new();
    let mut next = 0;
    while next < 1024 || !probes.is_empty() {
        while next < 1024 && probes.len() < 64 {
            let index = next;
            let (x, z) = ((region_x << 5) + (index % 32), (region_z << 5) + (index / 32));
            probes.push(async move { (index, world.is_chunk_generated(x, z).await) });
            next += 1;
        }
        if let Some((index, is_generated)) = probes.next().await {
            generated[usize::try_from(index).unwrap_or(0)] = is_generated;
        }
    }
    generated
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn progress_message_matches_chunky_format() {
        let progress = Progress {
            world: "world".into(),
            chunk_count: 1234,
            percent_complete: 12.345,
            hours: 1,
            minutes: 2,
            seconds: 3,
            rate: 45.67,
            chunk_x: -4,
            chunk_z: 5,
            ..Progress::default()
        };
        crate::translator::set_language("en");
        let (key, message_args) = progress.message();
        assert_eq!(
            crate::translator::translate(key, &message_args),
            "Task running for world. Processed: 1234 chunks (12.35%), ETA: 1:02:03, Rate: 45.7 cps, Current: -4, 5"
        );
    }
}
