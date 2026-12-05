//! Plugin-wide state, the equivalent of Chunky's `Chunky` class, and message helpers.

use std::collections::HashMap;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use pumpkin_plugin_api_v0_2::command::CommandSender;
use pumpkin_plugin_api_v0_2::{Server, TextComponent};

use crate::api::{ApiEvent, Reason};
use crate::config::Config;
use crate::generation::GenerationTask;
use crate::region_cache::RegionCache;
use crate::selection::{Selection, SelectionBuilder};
use crate::tasks::TaskLoader;
use crate::trim_filter::TrimFilter;
use crate::translator;

/// Something `/chunky confirm` runs.
pub enum PendingAction {
    Start(Selection),
    CancelAll,
    Cancel(String),
    Trim { selection: Selection, inside: bool, filters: Vec<TrimFilter> },
}

pub struct Chunky {
    pub config: Config,
    pub selection: SelectionBuilder,
    pub generation_tasks: HashMap<String, Arc<Mutex<GenerationTask>>>,
    /// Cancel flags of running trims; a world can run more than one, as in Chunky.
    pub trim_tasks: HashMap<String, Vec<Arc<AtomicBool>>>,
    pending: HashMap<String, (PendingAction, Instant)>,
    pub region_cache: RegionCache,
    pub limit: f64,
    pub task_loader: TaskLoader,
    /// Worlds paused by the player-count rule, continued when players leave.
    pub player_paused: Vec<String>,
    /// Plugins that asked for API events over IPC.
    pub subscribers: Vec<String>,
    pub disabled: bool,
    /// World names, refreshed every few seconds for IPC calls, which get no server handle.
    pub worlds: Vec<String>,
}

static STATE: Mutex<Option<Chunky>> = Mutex::new(None);

pub fn init(default_world: &str) {
    let config = Config::load();
    translator::set_language(config.language());
    let state = Chunky {
        config,
        selection: SelectionBuilder::new(default_world),
        generation_tasks: HashMap::new(),
        trim_tasks: HashMap::new(),
        pending: HashMap::new(),
        region_cache: RegionCache::default(),
        limit: crate::config::load_radius_limit(),
        task_loader: TaskLoader::new(),
        player_paused: Vec::new(),
        subscribers: Vec::new(),
        disabled: false,
        worlds: Vec::new(),
    };
    *lock_state() = Some(state);
}

fn lock_state() -> MutexGuard<'static, Option<Chunky>> {
    STATE.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Runs `f` on the state. The lock is never held across an await.
pub fn with<R>(f: impl FnOnce(&mut Chunky) -> R) -> Option<R> {
    lock_state().as_mut().map(f)
}

impl Chunky {
    pub fn take_pending(&mut self, sender: &str) -> Option<PendingAction> {
        self.pending.retain(|_, (_, expiry)| *expiry > Instant::now());
        self.pending.remove(sender).map(|(action, _)| action)
    }

    pub fn set_pending(&mut self, sender: &str, action: PendingAction) {
        let expiry = Instant::now() + std::time::Duration::from_secs(60);
        self.pending.insert(sender.to_string(), (action, expiry));
    }

    /// Port of `TaskLoader.cancelTask`; returns the event to send for a task that was paused.
    pub fn cancel_saved_task(&mut self, world: &str) -> Option<ApiEvent> {
        let mut task = self.task_loader.load_task(world)?;
        let paused = !task.cancelled && !self.generation_tasks.contains_key(world);
        task.stop(true);
        self.task_loader.save_task(&task);
        paused.then(|| task.complete_event(Reason::Cancelled))
    }

    /// Port of `TaskLoader.cancelTasks`.
    pub fn cancel_saved_tasks(&mut self, worlds: &[String]) -> Vec<ApiEvent> {
        worlds.iter().filter_map(|world| self.cancel_saved_task(world)).collect()
    }
}

pub fn now_millis() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX))
}

pub fn now_nanos() -> i64 {
    static START: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();
    let start = *START.get_or_init(Instant::now);
    i64::try_from(start.elapsed().as_nanos()).unwrap_or(i64::MAX)
}

pub fn text(key: &str, prefixed: bool, args: &[String]) -> String {
    let message = translator::translate(key, args);
    if prefixed { format!("[Chunky] {message}") } else { message }
}

fn component(message: &str) -> TextComponent {
    TextComponent::from_legacy_string(&section_codes(message))
}

/// Turns `&` colour codes into `§` codes the way Bukkit's `translateAlternateColorCodes` does,
/// leaving any other `&` as text. Pumpkin's parser would drop the character after every `&`.
pub fn section_codes(message: &str) -> String {
    let mut out = String::with_capacity(message.len());
    let mut chars = message.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '&' {
            if chars.peek() == Some(&'#') {
                let hex: String = chars.clone().skip(1).take(6).collect();
                if hex.len() == 6 && hex.chars().all(|h| h.is_ascii_hexdigit()) {
                    chars.nth(6);
                    out.push_str("§x");
                    for h in hex.chars() {
                        out.push('§');
                        out.push(h);
                    }
                    continue;
                }
            } else if let Some(&code) = chars.peek().filter(|n| "0123456789abcdefklmnorABCDEFKLMNOR".contains(**n)) {
                chars.next();
                out.push('§');
                out.push(code.to_ascii_lowercase());
                continue;
            }
        }
        out.push(c);
    }
    out
}

/// Drops `&` colour codes for log output.
pub fn strip_colors(message: &str) -> String {
    let mut out = String::with_capacity(message.len());
    let mut chars = message.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '&' {
            if chars.peek() == Some(&'#') {
                let hex: String = chars.clone().skip(1).take(6).collect();
                if hex.len() == 6 && hex.chars().all(|h| h.is_ascii_hexdigit()) {
                    chars.nth(6);
                    continue;
                }
            } else if chars.peek().is_some_and(|n| "0123456789abcdefklmnorABCDEFKLMNOR".contains(*n)) {
                chars.next();
                continue;
            }
        }
        out.push(c);
    }
    out
}

pub fn console(key: &str, args: &[String]) {
    tracing::info!("{}", strip_colors(&text(key, true, args)));
}

pub fn send(sender: &CommandSender, key: &str, prefixed: bool, args: &[String]) {
    sender.send_message(component(&text(key, prefixed, args)));
}

/// Who to tell about the end of work that outlives the command, since sender handles don't.
#[derive(Clone, Debug)]
pub enum Target {
    Console,
    Player(String),
}

impl Target {
    pub fn of(sender: &CommandSender) -> Self {
        if sender.is_player() { Self::Player(sender.get_name()) } else { Self::Console }
    }

    pub fn send(&self, server: &Server, key: &str, prefixed: bool, args: &[String]) {
        match self {
            Self::Console => console(key, args),
            Self::Player(name) => {
                if let Some(player) = server.get_player_by_name(name) {
                    player.send_system_message(component(&text(key, prefixed, args)), false);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn converts_codes() {
        assert_eq!(super::section_codes("&aGo & see &#A1b2c3x"), "§aGo & see §x§A§1§b§2§c§3x");
    }

    #[test]
    fn strips_colors() {
        assert_eq!(super::strip_colors("&cWarning: &#a1b2c3x & y&r"), "Warning: x & y");
    }
}
