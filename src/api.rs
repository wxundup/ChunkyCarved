//! Chunky's public API over Pumpkin IPC, its generation events, and the `tasks.log` writer.
//!
//! Requests are JSON objects such as `{"action":"startTask","world":"world","shape":"square",
//! "centerX":0,"centerZ":0,"radiusX":500,"radiusZ":500,"pattern":"region"}`. A plugin that sends
//! `{"action":"subscribe"}` receives every event as JSON through its own `handle_ipc_message`.

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::chunky::{self, now_millis};
use crate::generation::{self, GenerationTask};
use crate::selection::{Parameter, SelectionBuilder};
use crate::shape::shape_type;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "UPPERCASE")]
pub enum Reason {
    Completed,
    Paused,
    Cancelled,
}

#[derive(Clone, Debug, Serialize)]
#[serde(tag = "event", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum ApiEvent {
    GenerationStart {
        world: String,
        shape: String,
        center_x: f64,
        center_z: f64,
        radius_x: f64,
        radius_z: f64,
        pattern: String,
        owner: Option<String>,
        continued: bool,
    },
    GenerationProgress {
        world: String,
        chunks: u64,
        complete: bool,
        progress: f32,
        hours: i64,
        minutes: i64,
        seconds: i64,
        rate: f64,
        #[serde(rename = "x")]
        chunk_x: i32,
        #[serde(rename = "z")]
        chunk_z: i32,
    },
    GenerationComplete {
        world: String,
        shape: String,
        center_x: f64,
        center_z: f64,
        radius_x: f64,
        radius_z: f64,
        pattern: String,
        owner: Option<String>,
        chunks: u64,
        time: i64,
        reason: Reason,
    },
}

/// Logs start and completion to `tasks.log` and forwards every event to subscribers.
pub async fn broadcast(event: ApiEvent) {
    if let Some(line) = log_line(&event) {
        write_log(&line);
    }
    let subscribers = chunky::with(|c| c.subscribers.clone()).unwrap_or_default();
    if subscribers.is_empty() {
        return;
    }
    let Ok(bytes) = serde_json::to_vec(&event) else { return };
    for plugin in subscribers {
        let delivered = pumpkin_plugin_api_v0_2::host::ipc::send_ipc_message(plugin.clone(), bytes.clone()).await;
        if delivered.is_err() {
            // The plugin is gone; Chunky's event bus has no equivalent, so drop the subscription.
            chunky::with(|c| c.subscribers.retain(|s| s != &plugin));
        }
    }
}

/// The line `TaskLogger` writes for an event, without the timestamp.
fn log_line(event: &ApiEvent) -> Option<String> {
    let (head, world, owner, center, radius, shape, pattern) = match event {
        ApiEvent::GenerationStart {
            world, shape, center_x, center_z, radius_x, radius_z, pattern, owner, continued,
        } => (
            if *continued { "continued".to_string() } else { "started".to_string() },
            world, owner, (*center_x, *center_z), (*radius_x, *radius_z), shape, pattern,
        ),
        ApiEvent::GenerationComplete {
            world, shape, center_x, center_z, radius_x, radius_z, pattern, owner, reason, ..
        } => (
            format!("{reason:?}").to_lowercase(),
            world, owner, (*center_x, *center_z), (*radius_x, *radius_z), shape, pattern,
        ),
        ApiEvent::GenerationProgress { .. } => return None,
    };
    let mut line = format!("{head} world={world}");
    if let Some(owner) = owner {
        line.push_str(&format!(" owner={owner}"));
    }
    line.push_str(&format!(" center-x={} center-z={}", log_number(center.0), log_number(center.1)));
    line.push_str(&format!(" radius={}", log_number(radius.0)));
    if shape == shape_type::RECTANGLE || shape == shape_type::ELLIPSE {
        line.push_str(&format!(" radius-z={}", log_number(radius.1)));
    }
    line.push_str(&format!(" shape={shape}"));
    let parameter = Parameter::parse(pattern);
    line.push_str(&format!(" pattern={}", parameter.kind));
    if let Some(file) = parameter.value {
        line.push_str(&format!(" csv={file}"));
    }
    if let ApiEvent::GenerationComplete { chunks, time, .. } = event {
        let seconds = time / 1000;
        line.push_str(&format!(
            " chunks={chunks} time={}:{:02}:{:02}",
            seconds / 3600,
            seconds / 60 % 60,
            seconds % 60
        ));
    }
    Some(line)
}

#[expect(clippy::cast_possible_truncation, reason = "whole numbers print as Java longs")]
fn log_number(value: f64) -> String {
    if value == value.round() && value.is_finite() {
        (value as i64).to_string()
    } else {
        crate::tasks::java_double(value)
    }
}

fn write_log(line: &str) {
    use std::io::Write;
    let path = crate::config::data_path("tasks.log");
    let written = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)
        .and_then(|mut file| writeln!(file, "[{}] {line}", timestamp(now_millis() / 1000)));
    if let Err(error) = written {
        tracing::error!("Could not write {}: {error}", path.display());
    }
}

/// `yyyy-MM-dd HH:mm:ss` in UTC; the Wasm sandbox has no time zone.
pub fn timestamp(unix_seconds: i64) -> String {
    let days = unix_seconds.div_euclid(86_400);
    let secs = unix_seconds.rem_euclid(86_400);
    // Howard Hinnant's civil_from_days.
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!(
        "{year:04}-{month:02}-{day:02} {:02}:{:02}:{:02}",
        secs / 3600,
        secs / 60 % 60,
        secs % 60
    )
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Request {
    action: String,
    world: Option<String>,
    shape: Option<String>,
    center_x: Option<f64>,
    center_z: Option<f64>,
    radius_x: Option<f64>,
    radius_z: Option<f64>,
    pattern: Option<String>,
}

/// Answers one IPC request; port of `ChunkyAPIImpl`.
pub fn handle(sender: &str, message: &[u8], world_names: &[String]) -> Result<Vec<u8>, String> {
    let request: Request = serde_json::from_slice(message).map_err(|e| format!("invalid request: {e}"))?;
    let world = request.world.as_deref().and_then(|w| find_world(world_names, w));
    let result: Value = match request.action.as_str() {
        "version" => json!(0),
        "subscribe" => {
            chunky::with(|c| {
                if !c.subscribers.iter().any(|s| s == sender) {
                    c.subscribers.push(sender.to_string());
                }
            });
            json!(true)
        }
        "unsubscribe" => {
            chunky::with(|c| c.subscribers.retain(|s| s != sender));
            json!(true)
        }
        "isRunning" => json!(world.is_some_and(|w| is_running(&w))),
        "startTask" => json!(world.is_some_and(|w| start_task(&w, &request))),
        "pauseTask" => json!(world.is_some_and(|w| pause_task(&w))),
        "continueTask" => json!(world.is_some_and(|w| continue_task(&w))),
        "cancelTask" => json!(world.is_some_and(|w| cancel_task(&w))),
        other => return Err(format!("unknown action: {other}")),
    };
    serde_json::to_vec(&result).map_err(|e| e.to_string())
}

/// Chunky's `Input.tryWorld` on Fabric: a dimension key, with or without the `minecraft:`
/// namespace, or a dimension path such as `the_nether`.
pub fn find_world(world_names: &[String], input: &str) -> Option<String> {
    if input.is_empty() {
        return None;
    }
    let key = if input.contains(':') { input.to_string() } else { format!("minecraft:{input}") };
    world_names
        .iter()
        .find(|w| **w == key)
        .or_else(|| world_names.iter().find(|w| w.split_once(':').is_some_and(|(_, path)| path == input)))
        .cloned()
}

pub fn is_running(world: &str) -> bool {
    chunky::with(|c| c.generation_tasks.contains_key(world)).unwrap_or(false)
}

fn start_task(world: &str, request: &Request) -> bool {
    let Some(task) = chunky::with(|c| {
        if c.generation_tasks.contains_key(world) {
            return None;
        }
        let mut builder = SelectionBuilder::new(world);
        builder.shape = request.shape.clone().unwrap_or_else(|| shape_type::SQUARE.to_string());
        builder.center(request.center_x.unwrap_or(0.0), request.center_z.unwrap_or(0.0));
        builder.radius_x = request.radius_x.unwrap_or(crate::selection::DEFAULT_RADIUS);
        builder.radius_z = request.radius_z.unwrap_or(builder.radius_x);
        builder.pattern = Parameter::parse(request.pattern.as_deref().unwrap_or("region"));
        let task = std::sync::Arc::new(std::sync::Mutex::new(GenerationTask::new(builder.build())));
        c.generation_tasks.insert(world.to_string(), task.clone());
        Some(task)
    })
    .flatten() else {
        return false;
    };
    generation::spawn(task);
    true
}

pub fn pause_task(world: &str) -> bool {
    chunky::with(|c| match c.generation_tasks.get(world) {
        Some(task) => {
            generation::lock(task).stop(false);
            true
        }
        None => false,
    })
    .unwrap_or(false)
}

pub fn continue_task(world: &str) -> bool {
    let Some(task) = chunky::with(|c| {
        let task = c.task_loader.load_task(world).filter(|t| !t.cancelled)?;
        if c.generation_tasks.contains_key(world) {
            return None;
        }
        let task = std::sync::Arc::new(std::sync::Mutex::new(task));
        c.generation_tasks.insert(world.to_string(), task.clone());
        Some(task)
    })
    .flatten() else {
        return false;
    };
    generation::spawn(task);
    true
}

pub fn cancel_task(world: &str) -> bool {
    let cancelled = chunky::with(|c| {
        if !c.generation_tasks.contains_key(world) {
            return None;
        }
        let event = c.cancel_saved_task(world);
        if let Some(task) = c.generation_tasks.remove(world) {
            generation::lock(&task).stop(true);
        }
        Some(event)
    })
    .flatten();
    match cancelled {
        Some(event) => {
            spawn_broadcast(event);
            true
        }
        None => false,
    }
}

/// Sends an event from code that can't await, such as a command handler holding the state.
pub fn spawn_broadcast(event: Option<ApiEvent>) {
    if let Some(event) = event {
        crate::rt::spawn(move |_server| broadcast(event));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_worlds_by_key_or_path() {
        let worlds = vec!["minecraft:overworld".to_string(), "minecraft:the_nether".to_string(), "custom:mines".to_string()];
        assert_eq!(find_world(&worlds, "overworld").as_deref(), Some("minecraft:overworld"));
        assert_eq!(find_world(&worlds, "minecraft:the_nether").as_deref(), Some("minecraft:the_nether"));
        assert_eq!(find_world(&worlds, "mines").as_deref(), Some("custom:mines"));
        assert_eq!(find_world(&worlds, "world"), None);
        assert_eq!(find_world(&worlds, ""), None);
    }

    #[test]
    fn timestamps() {
        assert_eq!(timestamp(0), "1970-01-01 00:00:00");
        assert_eq!(timestamp(1_764_892_800 + 3661), "2025-12-05 01:01:01");
        assert_eq!(timestamp(951_782_400), "2000-02-29 00:00:00");
    }

    #[test]
    fn log_lines_match_task_logger() {
        let start = ApiEvent::GenerationStart {
            world: "world".into(),
            shape: "rectangle".into(),
            center_x: 0.0,
            center_z: -12.5,
            radius_x: 500.0,
            radius_z: 250.0,
            pattern: "csv=foo".into(),
            owner: Some("Steve".into()),
            continued: false,
        };
        assert_eq!(
            log_line(&start).unwrap(),
            "started world=world owner=Steve center-x=0 center-z=-12.5 radius=500 radius-z=250 shape=rectangle pattern=csv csv=foo"
        );
        let complete = ApiEvent::GenerationComplete {
            world: "world".into(),
            shape: "square".into(),
            center_x: 0.0,
            center_z: 0.0,
            radius_x: 500.0,
            radius_z: 500.0,
            pattern: "region".into(),
            owner: None,
            chunks: 4096,
            time: 3_723_000,
            reason: Reason::Completed,
        };
        assert_eq!(
            log_line(&complete).unwrap(),
            "completed world=world center-x=0 center-z=0 radius=500 shape=square pattern=region chunks=4096 time=1:02:03"
        );
    }

    #[test]
    fn events_serialize_like_chunky_records() {
        let event = ApiEvent::GenerationProgress {
            world: "world".into(),
            chunks: 1,
            complete: false,
            progress: 50.0,
            hours: 0,
            minutes: 0,
            seconds: 1,
            rate: 2.0,
            chunk_x: 3,
            chunk_z: 4,
        };
        let json = serde_json::to_value(&event).unwrap();
        assert_eq!(json["event"], "generationProgress");
        assert_eq!(json["x"], 3);
        assert_eq!(json["complete"], false);
    }
}
