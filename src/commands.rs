//! `/chunky` and its subcommands, dispatched the way Chunky's Bukkit `onCommand` does it.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};

use pumpkin_plugin_api_v0_2::Server;
use pumpkin_plugin_api_v0_2::command::CommandSender;

use crate::chunky::{self, PendingAction, Target, now_millis, strip_colors, text};
use crate::debug_map::{self, GenerationMap};
use crate::generation::{self, GenerationTask};
use crate::iterator::pattern;
use crate::selection::{Parameter, Selection};
use crate::shape::shape_type;
use crate::translator::translate;
use crate::trim::{self, Trim};
use crate::{api, args, input, trim_filter};

/// Every subcommand; also the order `/chunky <tab>` lists them in.
pub const COMMANDS: [&str; 22] = [
    "cancel", "center", "confirm", "continue", "corners", "debug", "help", "limit", "pattern", "pause",
    "progress", "quiet", "radius", "reload", "selection", "shape", "silent", "spawn", "start", "trim",
    "world", "worldborder",
];

/// `HelpCommand.helpCommands`, minus `border`, which only exists with the ChunkyBorder add-on.
const HELP_COMMANDS: [&str; 19] = [
    "start", "pause", "continue", "cancel", "world", "worldborder", "center", "spawn", "radius", "corners",
    "shape", "pattern", "silent", "quiet", "limit", "trim", "selection", "progress", "reload",
];

/// Pumpkin requires plugin permissions to carry the plugin name as a namespace.
pub const PERMISSION_NAMESPACE: &str = "ChunkyCarved";
/// `getServer().getMaxWorldSize()` with vanilla's default `max-world-size`.
const MAX_WORLD_SIZE: i32 = 29_999_984;

pub fn permission(sub: Option<&str>) -> String {
    match sub {
        Some(sub) => format!("{PERMISSION_NAMESPACE}:chunky.command.{sub}"),
        None => format!("{PERMISSION_NAMESPACE}:chunky.command"),
    }
}

/// Where command output goes: the sender, or the log for work the plugin starts itself.
pub enum Out<'a> {
    Sender(&'a CommandSender),
    Console,
}

impl Out<'_> {
    fn send(&self, key: &str, prefixed: bool, message_args: &[String]) {
        match self {
            Self::Sender(sender) => chunky::send(sender, key, prefixed, message_args),
            Self::Console => tracing::info!("{}", strip_colors(&text(key, prefixed, message_args))),
        }
    }

    fn msg(&self, key: &str, message_args: &[String]) {
        self.send(key, false, message_args);
    }

    fn prefixed(&self, key: &str, message_args: &[String]) {
        self.send(key, true, message_args);
    }

    fn is_player(&self) -> bool {
        matches!(self, Self::Sender(sender) if sender.is_player())
    }

    /// The owner recorded on tasks this sender starts.
    fn player_name(&self) -> Option<String> {
        match self {
            Self::Sender(sender) if sender.is_player() => Some(sender.get_name()),
            _ => None,
        }
    }

    /// The key `/chunky confirm` looks pending actions up by.
    fn pending_key(&self) -> String {
        match self {
            Self::Sender(sender) => sender.get_name(),
            Self::Console => String::new(),
        }
    }

    fn target(&self) -> Target {
        match self {
            Self::Sender(sender) => Target::of(sender),
            Self::Console => Target::Console,
        }
    }

    async fn has_permission(&self, sub: &str) -> bool {
        match self {
            Self::Sender(sender) => sender.has_permission(permission(Some(sub))).await,
            Self::Console => true,
        }
    }
}

/// Port of `CommandArguments`: `size` stays the original count while `next` consumes.
struct Args {
    size: usize,
    queue: VecDeque<String>,
}

impl Args {
    fn new(tokens: Vec<String>) -> Self {
        Self { size: tokens.len(), queue: tokens.into() }
    }

    fn next(&mut self) -> Option<String> {
        self.queue.pop_front()
    }

    fn remaining(&mut self) -> Vec<String> {
        self.queue.drain(..).collect()
    }

    fn joined(&mut self) -> String {
        self.remaining().join(" ")
    }
}

struct Ctx<'a> {
    out: Out<'a>,
    server: &'a Server,
    worlds: Vec<String>,
}

impl Ctx<'_> {
    fn world_not_found(&self, name: &str) {
        self.out.prefixed("format_world_not_found", &args![name, input::worlds(&self.worlds)]);
    }

    fn find_world(&self, name: &str) -> Option<String> {
        api::find_world(&self.worlds, name)
    }
}

pub fn world_names(server: &Server) -> Vec<String> {
    // Pumpkin names every dimension's world after the level folder, so the dimension key is
    // the identifier, as on Chunky's Fabric and Forge builds.
    server.get_all_worlds().iter().map(pumpkin_plugin_api_v0_2::wit::pumpkin::plugin::world::World::get_dimension).collect()
}

fn split(input: &str) -> Vec<String> {
    if input.is_empty() { Vec::new() } else { input.split(' ').map(str::to_string).collect() }
}

fn shape_name(shape: &str) -> String {
    translate(&format!("shape_{shape}"), &[])
}

fn sorted(items: &[&str]) -> String {
    let mut items = items.to_vec();
    items.sort_unstable();
    items.join(", ")
}

fn selection() -> Option<Selection> {
    chunky::with(|c| c.selection.build())
}

/// Runs `/chunky <input>`.
pub async fn execute(out: Out<'_>, server: &Server, input: &str) {
    let tokens = split(input);
    let sub = tokens.first().map(|t| t.to_lowercase()).filter(|s| COMMANDS.contains(&s.as_str()));
    let args = Args::new(tokens.get(1..).map(<[String]>::to_vec).unwrap_or_default());
    let ctx = Ctx { worlds: world_names(server), out, server };
    let Some(sub) = sub else {
        help(&ctx, args);
        return;
    };
    if !ctx.out.has_permission(&sub).await {
        ctx.out.msg("command_no_permission", &[]);
        return;
    }
    match sub.as_str() {
        "cancel" => cancel(&ctx, args),
        "center" => center(&ctx, args),
        "confirm" => confirm(&ctx),
        "continue" => continue_tasks(&ctx, args),
        "corners" => corners(&ctx, args),
        "debug" => debug(&ctx, args),
        "help" => help(&ctx, args),
        "limit" => limit(&ctx, args),
        "pattern" => set_pattern(&ctx, args),
        "pause" => pause(&ctx, args),
        "progress" => progress(&ctx),
        "quiet" => quiet(&ctx, args),
        "radius" => radius(&ctx, args),
        "reload" => reload(&ctx, args),
        "selection" => show_selection(&ctx),
        "shape" => set_shape(&ctx, args),
        "silent" => silent(&ctx),
        "spawn" => spawn(&ctx),
        "start" => start(&ctx, args),
        "trim" => trim(&ctx, args),
        "world" => world(&ctx, args),
        "worldborder" => worldborder(&ctx, args),
        _ => help(&ctx, Args::new(Vec::new())),
    }
}

/// `/chunky continue` as the console, for `continueOnRestart`.
pub fn continue_on_restart(server: &Server) {
    let ctx = Ctx { worlds: world_names(server), out: Out::Console, server };
    continue_tasks(&ctx, Args::new(Vec::new()));
}

/// Port of `onTabComplete`; `remaining` is everything typed after `/chunky `.
pub async fn suggest(out: Out<'_>, server: &Server, remaining: &str) -> Vec<String> {
    let tokens: Vec<String> = remaining.split(' ').map(str::to_string).collect();
    let last = tokens.last().map(|t| t.to_lowercase()).unwrap_or_default();
    let mut suggestions = Vec::new();
    if tokens.len() == 1 {
        for name in COMMANDS {
            if out.has_permission(name).await {
                suggestions.push(name.to_string());
            }
        }
    } else {
        let sub = tokens[0].to_lowercase();
        if COMMANDS.contains(&sub.as_str()) && out.has_permission(&sub).await {
            suggestions = sub_suggestions(&sub, &tokens[1..], &world_names(server));
        }
    }
    suggestions.retain(|s| s.to_lowercase().contains(&last));
    suggestions
}

fn sub_suggestions(sub: &str, args: &[String], worlds: &[String]) -> Vec<String> {
    let owned = |items: &[&str]| items.iter().map(|s| (*s).to_string()).collect::<Vec<_>>();
    match (sub, args.len()) {
        ("start" | "trim" | "worldborder" | "pause" | "cancel" | "continue" | "world", 1) => worlds.to_vec(),
        ("start" | "trim", 2) => owned(&shape_type::ALL),
        ("trim", 7) => owned(&["inside", "outside"]),
        ("trim", n) if n > 7 => trim_filter::suggestions(&args[7..]),
        ("reload", 1) => owned(&["config", "tasks"]),
        ("debug", 1) => owned(&["map"]),
        ("pattern", 1) => owned(&pattern::ALL),
        ("shape", 1) => owned(&shape_type::ALL),
        _ => Vec::new(),
    }
}

/// The world, shape, center and radii arguments `start` and `trim` share.
fn parse_selection(ctx: &Ctx, args: &mut Args, help_key: &str) -> bool {
    if args.size > 0 {
        let name = args.next().unwrap_or_default();
        match ctx.find_world(&name) {
            Some(world) => {
                chunky::with(|c| c.selection.world = world);
            }
            None => {
                ctx.world_not_found(&name);
                return false;
            }
        }
    }
    if args.size > 1 {
        let name = args.next().unwrap_or_default();
        match input::try_shape(&name) {
            Some(shape) => {
                chunky::with(|c| c.selection.shape = shape);
            }
            None => {
                ctx.out.prefixed("format_shape_not_found", &args![name, sorted(&shape_type::ALL)]);
                return false;
            }
        }
    }
    let coordinate = |value: Option<String>| {
        value.as_deref().and_then(input::try_double_suffixed).filter(|c| !input::is_past_world_limit(*c))
    };
    let radius = |value: Option<String>| coordinate(value).filter(|r| *r >= 0.0);
    if args.size > 2 {
        let (x, z) = (coordinate(args.next()), coordinate(args.next()));
        let (Some(x), Some(z)) = (x, z) else {
            ctx.out.msg(help_key, &[]);
            return false;
        };
        chunky::with(|c| {
            c.selection.center(x, z);
        });
    }
    if args.size > 4 {
        let Some(r) = radius(args.next()) else {
            ctx.out.msg(help_key, &[]);
            return false;
        };
        chunky::with(|c| {
            c.selection.radius(r);
        });
    }
    if args.size > 5 {
        let Some(r) = radius(args.next()) else {
            ctx.out.msg(help_key, &[]);
            return false;
        };
        chunky::with(|c| c.selection.radius_z = r);
    }
    true
}

fn start(ctx: &Ctx, mut args: Args) {
    if !parse_selection(ctx, &mut args, "help_start") {
        return;
    }
    let Some((current, running, limit, saved)) = chunky::with(|c| {
        let current = c.selection.build();
        let running = c.generation_tasks.contains_key(&current.world);
        let saved = c.task_loader.load_task(&current.world).is_some_and(|t| !t.cancelled);
        (current, running, c.limit, saved)
    }) else {
        return;
    };
    if running {
        ctx.out.prefixed("format_started_already", &args![current.world]);
        return;
    }
    if current.radius_x > limit {
        ctx.out.prefixed("format_start_limit", &args![input::number(limit)]);
        return;
    }
    if saved {
        chunky::with(|c| c.set_pending(&ctx.out.pending_key(), PendingAction::Start(current)));
        ctx.out.prefixed("format_start_confirm", &args!["/chunky continue", "/chunky confirm"]);
    } else {
        start_task(&ctx.out, current);
    }
}

fn start_task(out: &Out, selection: Selection) {
    let mut task = GenerationTask::new(selection.clone());
    task.owner = out.player_name();
    let task = Arc::new(Mutex::new(task));
    chunky::with(|c| c.generation_tasks.insert(selection.world.clone(), task.clone()));
    generation::spawn(task);
    out.prefixed(
        "format_start",
        &args![
            selection.world,
            shape_name(&selection.shape),
            input::number(selection.center_x),
            input::number(selection.center_z),
            input::radius(&selection)
        ],
    );
}

fn confirm(ctx: &Ctx) {
    let Some(action) = chunky::with(|c| c.take_pending(&ctx.out.pending_key())).flatten() else {
        ctx.out.prefixed("format_confirm", &[]);
        return;
    };
    match action {
        PendingAction::Start(selection) => {
            if chunky::with(|c| c.generation_tasks.contains_key(&selection.world)).unwrap_or(false) {
                ctx.out.prefixed("format_started_already", &args![selection.world]);
            } else {
                start_task(&ctx.out, selection);
            }
        }
        PendingAction::Cancel(world) => {
            ctx.out.prefixed("format_cancel", &args![world]);
            let event = chunky::with(|c| {
                let event = c.cancel_saved_task(&world);
                if let Some(task) = c.generation_tasks.remove(&world) {
                    generation::lock(&task).stop(true);
                }
                for trim in c.trim_tasks.remove(&world).unwrap_or_default() {
                    trim.store(true, std::sync::atomic::Ordering::Relaxed);
                }
                event
            })
            .flatten();
            api::spawn_broadcast(event);
        }
        PendingAction::CancelAll => {
            ctx.out.prefixed("format_cancel_all", &[]);
            let events = chunky::with(|c| {
                let events = c.cancel_saved_tasks(&ctx.worlds);
                for (_, task) in c.generation_tasks.drain() {
                    generation::lock(&task).stop(true);
                }
                for trim in c.trim_tasks.drain().flat_map(|(_, flags)| flags) {
                    trim.store(true, std::sync::atomic::Ordering::Relaxed);
                }
                events
            })
            .unwrap_or_default();
            for event in events {
                api::spawn_broadcast(Some(event));
            }
        }
        PendingAction::Trim { selection, inside, filters } => {
            trim::spawn(Trim { selection, inside, filters, target: ctx.out.target() });
        }
    }
}

fn cancel(ctx: &Ctx, mut args: Args) {
    let nothing = chunky::with(|c| {
        c.generation_tasks.is_empty()
            && c.task_loader.load_tasks(&ctx.worlds).iter().all(|t| t.cancelled)
            && c.trim_tasks.is_empty()
    })
    .unwrap_or(true);
    if nothing {
        ctx.out.prefixed("format_cancel_no_tasks", &[]);
        return;
    }
    let action = if args.size > 0 {
        let name = args.joined();
        let Some(world) = ctx.find_world(&name) else {
            ctx.world_not_found(&name);
            return;
        };
        PendingAction::Cancel(world)
    } else {
        PendingAction::CancelAll
    };
    chunky::with(|c| c.set_pending(&ctx.out.pending_key(), action));
    ctx.out.prefixed("format_cancel_confirm", &args!["/chunky confirm"]);
}

fn continue_tasks(ctx: &Ctx, mut args: Args) {
    let worlds = if args.size > 0 {
        let name = args.joined();
        let Some(world) = ctx.find_world(&name) else {
            ctx.world_not_found(&name);
            return;
        };
        vec![world]
    } else {
        ctx.worlds.clone()
    };
    let tasks = chunky::with(|c| c.task_loader.load_tasks(&worlds)).unwrap_or_default();
    if tasks.iter().all(|t| t.cancelled) {
        ctx.out.prefixed("format_continue_no_tasks", &[]);
        return;
    }
    for mut task in tasks.into_iter().filter(|t| !t.cancelled) {
        let world = task.selection.world.clone();
        if let Some(owner) = ctx.out.player_name() {
            task.owner = Some(owner);
        }
        let task = Arc::new(Mutex::new(task));
        let inserted = chunky::with(|c| {
            if c.generation_tasks.contains_key(&world) {
                false
            } else {
                c.generation_tasks.insert(world.clone(), task.clone());
                true
            }
        })
        .unwrap_or(false);
        if inserted {
            generation::spawn(task);
            ctx.out.prefixed("format_continue", &args![world]);
        } else {
            ctx.out.prefixed("format_started_already", &args![world]);
        }
    }
}

fn pause(ctx: &Ctx, mut args: Args) {
    if chunky::with(|c| c.generation_tasks.is_empty()).unwrap_or(true) {
        ctx.out.prefixed("format_pause_no_tasks", &[]);
        return;
    }
    if args.size > 0 {
        let name = args.joined();
        match ctx.find_world(&name) {
            None => ctx.world_not_found(&name),
            Some(world) if !api::pause_task(&world) => ctx.out.msg("help_pause", &[]),
            Some(world) => ctx.out.prefixed("format_pause", &args![world]),
        }
        return;
    }
    let worlds: Vec<String> = chunky::with(|c| {
        c.generation_tasks
            .iter()
            .map(|(world, task)| {
                generation::lock(task).stop(false);
                world.clone()
            })
            .collect()
    })
    .unwrap_or_default();
    for world in worlds {
        ctx.out.prefixed("format_pause", &args![world]);
    }
}

fn progress(ctx: &Ctx) {
    let updates: Vec<_> = chunky::with(|c| {
        ctx.worlds
            .iter()
            .filter_map(|world| c.generation_tasks.get(world).map(|task| generation::lock(task).progress.message()))
            .collect()
    })
    .unwrap_or_default();
    if chunky::with(|c| c.generation_tasks.is_empty()).unwrap_or(true) {
        ctx.out.prefixed("format_progress_no_tasks", &[]);
        return;
    }
    for (key, message_args) in updates {
        ctx.out.prefixed(key, &message_args);
    }
}

fn help(ctx: &Ctx, mut args: Args) {
    let count = HELP_COMMANDS.len();
    let page_last = count / 8;
    let page = if args.size < 1 {
        0
    } else {
        let requested = args.next().as_deref().and_then(input::try_integer).unwrap_or(1);
        usize::try_from(requested.saturating_sub(1).max(0)).unwrap_or(0) % (page_last + 1)
    };
    let (first, last) = if ctx.out.is_player() { (8 * page, (8 * page + 8).min(count)) } else { (0, count) };
    let mut help = String::new();
    for command in &HELP_COMMANDS[first..last] {
        help.push('\n');
        help.push_str(&translate(&format!("help_{command}"), &[]));
    }
    if ctx.out.is_player() && page != page_last {
        help.push('\n');
        help.push_str(&translate("help_more", &args![format!("/chunky help {}", page + 2)]));
    }
    ctx.out.msg("help_menu", &[help]);
}

fn limit(ctx: &Ctx, mut args: Args) {
    let Some(limit) = args.next().as_deref().and_then(input::try_integer) else {
        ctx.out.msg("help_limit", &[]);
        return;
    };
    let limit = limit.max(0);
    let world = chunky::with(|c| {
        c.selection.rate_limit = limit;
        let world = c.selection.world.clone();
        if let Some(task) = c.generation_tasks.get(&world) {
            generation::lock(task).rate_limiter.set_limit(limit);
        } else if let Some(mut task) = c.task_loader.load_task(&world).filter(|t| !t.cancelled) {
            task.rate_limiter.set_limit(limit);
            c.task_loader.save_task(&task);
        }
        world
    })
    .unwrap_or_default();
    if limit == 0 {
        ctx.out.prefixed("format_limit_disabled", &args![world]);
    } else {
        ctx.out.prefixed("format_limit", &args![world, limit]);
    }
}

fn quiet(ctx: &Ctx, mut args: Args) {
    let Some(interval) = args.next().as_deref().and_then(input::try_integer) else {
        ctx.out.msg("help_quiet", &[]);
        return;
    };
    let interval = interval.max(0);
    chunky::with(|c| c.config.update_interval = interval);
    ctx.out.prefixed("format_quiet", &args![interval]);
}

fn silent(ctx: &Ctx) {
    let silent = chunky::with(|c| {
        c.config.silent = !c.config.silent;
        c.config.silent
    })
    .unwrap_or(false);
    let status = translate(if silent { "enabled" } else { "disabled" }, &[]);
    ctx.out.prefixed("format_silent", &args![status]);
}

fn reload(ctx: &Ctx, mut args: Args) {
    if args.next().as_deref() == Some("tasks") {
        if !chunky::with(|c| c.generation_tasks.is_empty()).unwrap_or(true) {
            ctx.out.prefixed("format_reload_tasks_running", &[]);
            return;
        }
        chunky::with(|c| c.task_loader.reload());
    } else {
        chunky::with(|c| {
            c.config = crate::config::Config::load();
            crate::translator::set_language(c.config.language());
        });
    }
    ctx.out.prefixed("format_reload", &[]);
}

fn show_selection(ctx: &Ctx) {
    let Some(current) = selection() else { return };
    ctx.out.prefixed("format_selection", &[]);
    ctx.out.msg("format_selection_world", &args![current.world]);
    ctx.out.msg("format_selection_shape", &args![shape_name(&current.shape)]);
    ctx.out.msg(
        "format_selection_center",
        &args![input::number(current.center_x), input::number(current.center_z)],
    );
    if current.radius_x == current.radius_z {
        ctx.out.msg("format_selection_radius", &args![input::number(current.radius_x)]);
    } else {
        ctx.out.msg(
            "format_selection_radii",
            &args![input::number(current.radius_x), input::number(current.radius_z)],
        );
    }
}

fn set_shape(ctx: &Ctx, mut args: Args) {
    let Some(name) = args.next() else {
        ctx.out.msg("help_shape", &[]);
        return;
    };
    let Some(shape) = input::try_shape(&name) else {
        ctx.out.prefixed("format_shape_not_found", &args![name, sorted(&shape_type::ALL)]);
        return;
    };
    chunky::with(|c| c.selection.shape = shape.clone());
    ctx.out.prefixed("format_shape", &args![shape_name(&shape)]);
}

fn set_pattern(ctx: &Ctx, mut args: Args) {
    let Some(name) = args.next() else {
        ctx.out.msg("help_pattern", &[]);
        return;
    };
    let Some(kind) = input::try_pattern(&name) else {
        ctx.out.prefixed("format_pattern_not_found", &args![name, sorted(&pattern::ALL)]);
        return;
    };
    let value = args.next();
    if kind == pattern::CSV && value.is_none() {
        ctx.out.msg("help_pattern", &[]);
        return;
    }
    chunky::with(|c| c.selection.pattern = Parameter::new(&kind, value.as_deref()));
    ctx.out.prefixed("format_pattern", &args![translate(&format!("pattern_{kind}"), &[])]);
}

fn center(ctx: &Ctx, mut args: Args) {
    let x = args.next().as_deref().and_then(input::try_double_suffixed);
    let z = args.next().as_deref().and_then(input::try_double_suffixed);
    let (x, z) = match (x, z) {
        (None, None) => match &ctx.out {
            Out::Sender(sender) => sender.position().map_or((0.0, 0.0), |(x, _, z)| (x, z)),
            Out::Console => (0.0, 0.0),
        },
        (Some(x), Some(z)) => (x, z),
        _ => {
            ctx.out.msg("help_center", &[]);
            return;
        }
    };
    if input::is_past_world_limit(x) || input::is_past_world_limit(z) {
        ctx.out.msg("help_center", &[]);
        return;
    }
    chunky::with(|c| {
        c.selection.center(x, z);
    });
    ctx.out.prefixed("format_center", &args![input::number(x), input::number(z)]);
}

fn spawn(ctx: &Ctx) {
    let Some(current) = selection() else { return };
    if let Some(world) = ctx.server.get_world_by_name(&current.world) {
        let spawn = world.get_spawn_location().pos;
        chunky::with(|c| {
            c.selection.center(f64::from(spawn.x), f64::from(spawn.z));
        });
    }
    let Some(current) = selection() else { return };
    ctx.out.prefixed("format_center", &args![input::number(current.center_x), input::number(current.center_z)]);
}

fn radius(ctx: &Ctx, mut args: Args) {
    let Some(current) = selection() else { return };
    let parse = |value: Option<String>, base: f64| -> Option<f64> {
        let value = value?;
        let sign = input::try_sign(&value);
        let amount = input::try_double_suffixed(if sign.is_some() { &value[1..] } else { &value })?;
        if amount < 0.0 || input::is_past_world_limit(amount) {
            return None;
        }
        let result = sign.map_or(amount, |sign| base + sign * amount);
        (result >= 0.0 && !input::is_past_world_limit(result)).then_some(result)
    };
    let Some(radius_x) = parse(args.next(), current.radius_x) else {
        ctx.out.msg("help_radius", &[]);
        return;
    };
    let radius_z = match args.next() {
        Some(value) => {
            let Some(radius_z) = parse(Some(value), current.radius_z) else {
                ctx.out.msg("help_radius", &[]);
                return;
            };
            radius_z
        }
        None => radius_x,
    };
    chunky::with(|c| {
        c.selection.radius_x = radius_x;
        c.selection.radius_z = radius_z;
    });
    if radius_x == radius_z {
        ctx.out.prefixed("format_radius", &args![input::number(radius_x)]);
    } else {
        ctx.out.prefixed("format_radii", &args![input::number(radius_x), input::number(radius_z)]);
    }
    let same = radius_x == radius_z;
    let shape = match current.shape.as_str() {
        shape_type::SQUARE | shape_type::RECTANGLE => if same { shape_type::SQUARE } else { shape_type::RECTANGLE },
        shape_type::CIRCLE | shape_type::ELLIPSE => if same { shape_type::CIRCLE } else { shape_type::ELLIPSE },
        other => other,
    };
    if shape != current.shape {
        chunky::with(|c| c.selection.shape = shape.to_string());
        ctx.out.prefixed("format_shape", &args![shape_name(shape)]);
    }
}

fn corners(ctx: &Ctx, mut args: Args) {
    let mut next = || args.next().as_deref().and_then(input::try_double_suffixed);
    let (Some(x1), Some(z1), Some(x2), Some(z2)) = (next(), next(), next(), next()) else {
        ctx.out.msg("help_corners", &[]);
        return;
    };
    if [x1, z1, x2, z2].into_iter().any(input::is_past_world_limit) {
        ctx.out.msg("help_corners", &[]);
        return;
    }
    let (center_x, center_z) = (f64::midpoint(x1, x2), f64::midpoint(z1, z2));
    let (radius_x, radius_z) = ((x1 - x2).abs() / 2.0, (z1 - z2).abs() / 2.0);
    let Some(previous) = selection() else { return };
    chunky::with(|c| {
        c.selection.center(center_x, center_z);
        c.selection.radius_x = radius_x;
        c.selection.radius_z = radius_z;
    });
    ctx.out.prefixed("format_center", &args![input::number(center_x), input::number(center_z)]);
    let shape = if radius_x == radius_z {
        ctx.out.prefixed("format_radius", &args![input::number(radius_x)]);
        shape_type::SQUARE
    } else {
        ctx.out.prefixed("format_radii", &args![input::number(radius_x), input::number(radius_z)]);
        shape_type::RECTANGLE
    };
    chunky::with(|c| c.selection.shape = shape.to_string());
    if previous.shape != shape {
        ctx.out.prefixed("format_shape", &args![shape_name(shape)]);
    }
}

fn world(ctx: &Ctx, mut args: Args) {
    let size = args.size;
    let name = args.joined();
    let world = match &ctx.out {
        Out::Sender(sender) if size == 0 && sender.is_player() => sender.world().map(|w| w.get_dimension()),
        _ => ctx.find_world(&name),
    };
    let Some(world) = world else {
        if size > 0 {
            ctx.world_not_found(&name);
        } else {
            ctx.out.msg("help_world", &[]);
        }
        return;
    };
    chunky::with(|c| c.selection.world = world.clone());
    ctx.out.prefixed("format_world", &args![world]);
}

fn worldborder(ctx: &Ctx, mut args: Args) {
    if args.size > 0 {
        let name = args.next().unwrap_or_default();
        let Some(world) = ctx.find_world(&name) else {
            ctx.world_not_found(&name);
            return;
        };
        chunky::with(|c| c.selection.world = world);
    }
    let Some(previous) = selection() else { return };
    if let Some(world) = ctx.server.get_world_by_name(&previous.world) {
        let border = world.get_world_border();
        let radius = border.get_diameter() / 2.0;
        chunky::with(|c| {
            c.selection.center(border.get_center_x(), border.get_center_z());
            c.selection.radius_x = radius;
            c.selection.radius_z = radius;
        });
    }
    let Some(current) = selection() else { return };
    ctx.out.prefixed("format_center", &args![input::number(current.center_x), input::number(current.center_z)]);
    if current.radius_x == current.radius_z {
        ctx.out.prefixed("format_radius", &args![input::number(current.radius_x)]);
    } else {
        ctx.out.prefixed("format_radii", &args![input::number(current.radius_x), input::number(current.radius_z)]);
    }
    if previous.shape != current.shape {
        ctx.out.prefixed("format_shape", &args![shape_name(&current.shape)]);
    }
    if current.radius_x > f64::from(MAX_WORLD_SIZE) {
        ctx.out.prefixed("format_worldborder_too_large", &args![MAX_WORLD_SIZE]);
    }
}

fn trim(ctx: &Ctx, mut args: Args) {
    if !parse_selection(ctx, &mut args, "help_trim") {
        return;
    }
    let inside = if args.size > 6 {
        match args.next().map(|s| s.to_lowercase()).as_deref() {
            Some("inside") => true,
            Some("outside") => false,
            _ => {
                ctx.out.msg("help_trim", &[]);
                return;
            }
        }
    } else {
        false
    };
    let filters = match trim_filter::parse(&args.remaining(), now_millis() / 1000) {
        Ok(filters) => filters,
        Err(token) => {
            ctx.out.prefixed("format_trim_filter_invalid", &args![token, trim_filter::KEYS.join(", ")]);
            return;
        }
    };
    let Some(selection) = selection() else { return };
    let notices: Vec<_> = filters.iter().map(trim_filter::TrimFilter::notice).collect();
    let confirm_args = args![
        selection.world,
        shape_name(&selection.shape),
        input::number(selection.center_x),
        input::number(selection.center_z),
        input::radius(&selection),
        "/chunky confirm"
    ];
    chunky::with(|c| c.set_pending(&ctx.out.pending_key(), PendingAction::Trim { selection, inside, filters }));
    ctx.out.prefixed(if inside { "format_trim_confirm_inside" } else { "format_trim_confirm" }, &confirm_args);
    for (key, notice_args) in notices {
        ctx.out.prefixed(key, &notice_args);
    }
}

fn debug(ctx: &Ctx, mut args: Args) {
    if args.next().map(|s| s.to_lowercase()).as_deref() != Some("map") {
        ctx.out.msg("help_debug", &[]);
        return;
    }
    let Some(selection) = selection() else { return };
    ctx.out.prefixed("format_debug_map_start", &args![selection.world]);
    let target = ctx.out.target();
    crate::rt::spawn(move |server| async move {
        let name = selection.world.clone();
        let path = crate::config::data_path(&format!("debug/{}.png", name.replace(':', "/")));
        let Some(world) = server.get_world_by_name(&name) else {
            target.send(&server, "format_debug_map_failed", true, &args![name, "world not loaded"]);
            return;
        };
        let mut map = GenerationMap::new(&selection);
        map.scan(&world).await;
        let written = map.encode().and_then(|png| {
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
            }
            std::fs::write(&path, png).map_err(|e| e.to_string())
        });
        if let Err(error) = written {
            target.send(&server, "format_debug_map_failed", true, &args![name, error]);
            return;
        }
        #[expect(clippy::cast_precision_loss, reason = "chunk counts for display")]
        let count = |status: usize| input::number(map.counts[status] as f64);
        let approximate = if map.is_exact() { "" } else { "~" };
        target.send(
            &server,
            "format_debug_map",
            true,
            &args![
                name,
                crate::config::host_path(&path),
                format!("{approximate}{}", count(debug_map::FULL)),
                count(debug_map::UNFINISHED),
                count(debug_map::INCOMPLETE),
                count(debug_map::INVALID),
                format!("{approximate}{}", count(debug_map::MISSING))
            ],
        );
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn suggestions_by_position() {
        let worlds = vec!["world".to_string(), "world_nether".to_string()];
        let tokens = |s: &str| s.split(' ').map(str::to_string).collect::<Vec<_>>();
        assert_eq!(sub_suggestions("start", &tokens("w"), &worlds), worlds);
        assert_eq!(sub_suggestions("start", &tokens("world s"), &worlds).len(), 9);
        assert_eq!(sub_suggestions("trim", &tokens("world square 0 0 5 5 i"), &worlds), vec!["inside", "outside"]);
        assert_eq!(
            sub_suggestions("trim", &tokens("world square 0 0 5 5 outside unmodified=1d "), &worlds),
            vec!["inhabited="]
        );
        assert!(sub_suggestions("radius", &tokens("1"), &worlds).is_empty());
    }

    #[test]
    fn help_lists_every_command_on_three_player_pages() {
        assert_eq!(HELP_COMMANDS.len() / 8, 2);
        assert!(HELP_COMMANDS.iter().all(|c| COMMANDS.contains(c)));
    }
}
