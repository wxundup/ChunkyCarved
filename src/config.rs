use std::path::PathBuf;
use std::sync::OnceLock;

use serde::{Deserialize, Serialize};

static DATA_DIR: OnceLock<PathBuf> = OnceLock::new();

/// Sets the plugin data folder; called once from `on_load`.
pub fn set_data_dir(dir: &str) {
    let _ = DATA_DIR.set(PathBuf::from(dir));
}

/// A path inside the plugin data folder.
pub fn data_path(relative: &str) -> PathBuf {
    DATA_DIR.get().cloned().unwrap_or_default().join(relative)
}

/// How a data path looks from the server directory; Pumpkin mounts `plugins/data/<plugin>`
/// as the guest's `data` folder.
pub fn host_path(path: &std::path::Path) -> String {
    match path.strip_prefix("data") {
        Ok(rest) => format!("plugins/data/ChunkyCarved/{}", rest.display()),
        Err(_) => path.display().to_string(),
    }
}

/// Chunky reads its tuning knobs from JVM system properties such as `chunky.maxWorkingCount`.
/// Pumpkin passes per-plugin environment variables instead, so the same names are read from there.
/// Every tuning property Chunky reads; the plugin asks Pumpkin for read access to each.
pub const SYSTEM_PROPERTIES: [&str; 8] = [
    "chunky.sampleInterval",
    "chunky.autoSaveInterval",
    "chunky.playerPauseInterval",
    "chunky.ringWidth",
    "chunky.ringSplit",
    "chunky.ringAlternating",
    "chunky.stripWidth",
    "chunky.maxWorkingCount",
];

pub fn system_property(name: &str) -> Option<String> {
    std::env::var(name).ok()
}

pub fn system_property_int(name: &str) -> Option<i32> {
    system_property(name).and_then(|v| v.parse().ok())
}

/// `config.json`, the same model as Chunky's `GsonConfig` on Fabric, Forge and Sponge.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Config {
    pub version: i32,
    pub language: String,
    pub continue_on_restart: bool,
    pub force_load_existing_chunks: bool,
    pub silent: bool,
    pub update_interval: i32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub player_pause_count: Option<i32>,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            version: 2,
            language: "en".into(),
            continue_on_restart: false,
            force_load_existing_chunks: false,
            silent: false,
            update_interval: 1,
            player_pause_count: None,
        }
    }
}

impl Config {
    /// Loads `config.json`, writing the defaults first when it doesn't exist.
    pub fn load() -> Self {
        let path = data_path("config.json");
        match std::fs::read_to_string(&path) {
            Ok(text) => serde_json::from_str(&text).unwrap_or_else(|error| {
                tracing::error!("Could not read {}: {error}", path.display());
                Self::default()
            }),
            Err(_) => {
                let config = Self::default();
                if let Ok(text) = serde_json::to_string_pretty(&config)
                    && let Err(error) = std::fs::write(&path, text)
                {
                    tracing::error!("Could not write {}: {error}", path.display());
                }
                config
            }
        }
    }

    pub fn language(&self) -> &str {
        if crate::translator::is_valid_language(&self.language) { &self.language } else { "en" }
    }

    pub fn player_pause_count(&self) -> i32 {
        self.player_pause_count.unwrap_or(0)
    }
}

/// The host's radius cap from `.chunky.properties` (`radius-limit`), or unlimited.
pub fn load_radius_limit() -> f64 {
    std::fs::read_to_string(data_path(".chunky.properties"))
        .ok()
        .and_then(|text| properties::parse(&text).remove("radius-limit"))
        .and_then(|value| value.parse().ok())
        .unwrap_or(f64::MAX)
}

pub mod properties {
    use std::collections::HashMap;

    /// Reads `key=value` lines like `java.util.Properties`, without escape handling.
    pub fn parse(text: &str) -> HashMap<String, String> {
        text.lines()
            .map(str::trim_start)
            .filter(|line| !line.is_empty() && !line.starts_with('#') && !line.starts_with('!'))
            .filter_map(|line| {
                let split = line.find(['=', ':'])?;
                Some((line[..split].trim().to_string(), line[split + 1..].trim_start().to_string()))
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn config_reads_gson_names_and_defaults() {
        let config: Config = serde_json::from_str(r#"{"language":"de","playerPauseCount":3}"#).unwrap();
        assert_eq!(config.language, "de");
        assert_eq!(config.player_pause_count(), 3);
        assert_eq!(config.update_interval, 1);
        assert!(!config.continue_on_restart);
        let written = serde_json::to_string(&Config::default()).unwrap();
        assert!(written.contains("\"forceLoadExistingChunks\":false"));
        assert!(!written.contains("playerPauseCount"));
    }

    #[test]
    fn properties_parse() {
        let map = properties::parse("# comment\nradius-limit=5000\nworld = overworld\n");
        assert_eq!(map["radius-limit"], "5000");
        assert_eq!(map["world"], "overworld");
    }
}
