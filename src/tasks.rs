//! Port of Chunky's `TaskLoader`: one `tasks/<world>.properties` file per world.

use std::collections::HashMap;
use std::path::Path;

use crate::config::{data_path, properties};
use crate::generation::GenerationTask;
use crate::iterator::pattern;
use crate::selection::{DEFAULT_CENTER_X, DEFAULT_CENTER_Z, DEFAULT_RADIUS, Parameter, SelectionBuilder};
use crate::shape::shape_type;

const KEYS: [&str; 13] = [
    "world", "owner", "cancelled", "center-x", "center-z", "radius", "radius-z", "shape", "pattern",
    "csv", "rate-limit", "chunks", "time",
];

pub struct TaskLoader {
    tasks: HashMap<String, HashMap<String, String>>,
}

impl TaskLoader {
    pub fn new() -> Self {
        let mut loader = Self { tasks: HashMap::new() };
        loader.reload();
        loader
    }

    pub fn reload(&mut self) {
        let dir = data_path("tasks");
        if let Err(error) = std::fs::create_dir_all(&dir) {
            tracing::error!("Could not create {}: {error}", dir.display());
        }
        let mut files = Vec::new();
        walk(&dir, &mut files);
        for file in files {
            if let Ok(text) = std::fs::read_to_string(&file) {
                let task = properties::parse(&text);
                if let Some(world) = task.get("world").cloned() {
                    self.tasks.insert(world, task);
                }
            }
        }
    }

    pub fn load_task(&self, world: &str) -> Option<GenerationTask> {
        let task = self.tasks.get(world)?;
        let get = |key: &str| task.get(key).map(String::as_str);
        let double = |key: &str| get(key).and_then(crate::input::try_double);
        let radius_x = double("radius").unwrap_or(DEFAULT_RADIUS);
        let mut builder = SelectionBuilder::new(world);
        builder.center(
            double("center-x").unwrap_or(DEFAULT_CENTER_X),
            double("center-z").unwrap_or(DEFAULT_CENTER_Z),
        );
        builder.radius_x = radius_x;
        builder.radius_z = double("radius-z").unwrap_or(radius_x);
        builder.pattern = Parameter::new(get("pattern").unwrap_or(pattern::REGION), get("csv"));
        builder.shape = get("shape").unwrap_or(shape_type::SQUARE).to_string();
        builder.rate_limit = get("rate-limit").and_then(|v| v.parse().ok()).unwrap_or(0);
        let count = get("chunks").and_then(|v| v.parse().ok()).unwrap_or(0);
        let time = get("time").and_then(|v| v.parse().ok()).unwrap_or(0);
        let cancelled = get("cancelled").is_some_and(|v| v.eq_ignore_ascii_case("true"));
        let mut generation_task = GenerationTask::resume(builder.build(), count, time, cancelled);
        generation_task.owner = get("owner").map(str::to_string);
        Some(generation_task)
    }

    /// Every saved task for the given worlds, in that order.
    pub fn load_tasks(&self, worlds: &[String]) -> Vec<GenerationTask> {
        worlds.iter().filter_map(|world| self.load_task(world)).collect()
    }

    pub fn save_task(&mut self, task: &GenerationTask) {
        self.save_task_at(task, task.count(), task.total_time());
    }

    /// Saves the task as it was at `count` chunks and `time` milliseconds.
    pub fn save_task_at(&mut self, task: &GenerationTask, count: u64, time: i64) {
        let selection = &task.selection;
        let world = selection.world.clone();
        // Chunky reuses the stored properties, so keys from an earlier task stay unless overwritten.
        let entry = self.tasks.entry(world.clone()).or_default();
        let mut set = |key: &str, value: String| {
            entry.insert(key.to_string(), value);
        };
        set("world", world.clone());
        if let Some(owner) = &task.owner {
            set("owner", owner.clone());
        }
        set("cancelled", task.cancelled.to_string());
        set("center-x", java_double(selection.center_x));
        set("center-z", java_double(selection.center_z));
        set("radius", java_double(selection.radius_x));
        // Chunky stores the shape object's name, which turns `oval` into `ellipse`.
        let shape = if selection.shape == shape_type::OVAL { shape_type::ELLIPSE } else { selection.shape.as_str() };
        if shape == shape_type::RECTANGLE || shape == shape_type::ELLIPSE {
            set("radius-z", java_double(selection.radius_z));
        }
        // An unfinished `world` scan has no csv yet, so it resumes as `world` and scans again.
        let pattern = if task.iterator.needs_world_scan() {
            Parameter::parse(pattern::WORLD)
        } else {
            Parameter::parse(&task.iterator.name())
        };
        set("pattern", pattern.kind.clone());
        if pattern.kind == pattern::CSV
            && let Some(file) = pattern.value
        {
            set("csv", file);
        }
        set("shape", shape.to_string());
        set("rate-limit", task.rate_limiter.limit().to_string());
        set("chunks", count.to_string());
        set("time", time.to_string());
        let text: String = KEYS
            .iter()
            .filter_map(|key| entry.get(*key).map(|value| format!("{key}={value}\n")))
            .collect();
        let path = data_path(&format!("tasks/{}.properties", world.replace(':', "/")));
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        if let Err(error) = std::fs::write(&path, text) {
            tracing::error!("Could not save task {}: {error}", path.display());
        }
    }
}

fn walk(dir: &Path, files: &mut Vec<std::path::PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            walk(&path, files);
        } else if path.extension().is_some_and(|e| e == "properties") {
            files.push(path);
        }
    }
}

/// Java's `Double.toString`, so task files read the same as Chunky's.
pub fn java_double(value: f64) -> String {
    let abs = value.abs();
    if abs == 0.0 || (1e-3..1e7).contains(&abs) {
        let text = format!("{value}");
        return if text.contains('.') { text } else { format!("{text}.0") };
    }
    if !value.is_finite() {
        return if value.is_nan() { "NaN".into() } else if value > 0.0 { "Infinity".into() } else { "-Infinity".into() };
    }
    let text = format!("{value:e}");
    let (mantissa, exponent) = text.split_once('e').unwrap_or((&text, "0"));
    let mantissa = if mantissa.contains('.') { mantissa.to_string() } else { format!("{mantissa}.0") };
    format!("{mantissa}E{exponent}")
}

#[cfg(test)]
mod tests {
    use super::{TaskLoader, java_double};

    #[test]
    fn unfinished_world_scan_resumes_as_world() {
        let dir = std::env::temp_dir().join(format!("chunky-carved-tasks-{}", std::process::id()));
        crate::config::set_data_dir(dir.to_str().unwrap());
        let mut builder = crate::selection::SelectionBuilder::new("test:scan");
        builder.pattern = crate::selection::Parameter::new(crate::iterator::pattern::WORLD, None);
        let task = crate::generation::GenerationTask::new(builder.build());
        let mut loader = TaskLoader::new();
        loader.save_task(&task);
        let loaded = loader.load_task("test:scan").unwrap();
        assert!(loaded.iterator.needs_world_scan());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn java_double_strings() {
        assert_eq!(java_double(500.0), "500.0");
        assert_eq!(java_double(-25.5), "-25.5");
        assert_eq!(java_double(0.0), "0.0");
        assert_eq!(java_double(1.0e7), "1.0E7");
        assert_eq!(java_double(29_999_984.0), "2.9999984E7");
        assert_eq!(java_double(0.0001), "1.0E-4");
    }
}
