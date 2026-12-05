//! ChunkyCarved: a port of the Chunky pre-generation plugin to Pumpkin's v0.2 Wasm plugin API.

pub mod activity;
pub mod api;
pub mod chunky;
pub mod commands;
pub mod config;
pub mod debug_map;
pub mod generation;
pub mod input;
pub mod iterator;
pub mod rate_limiter;
pub mod rt;
pub mod region_cache;
pub mod selection;
pub mod shape;
pub mod sleep;
pub mod tasks;
#[macro_use]
pub mod translator;
pub mod trim;
pub mod trim_filter;

#[cfg(target_family = "wasm")]
mod plugin {
    use pumpkin_plugin_api_v0_2::command::{
        Arg, ArgumentType, Command, CommandError, CommandNode, CommandSender, CommandSuggestion, CommandSuggestions,
        ConsumedArgs, StringType, SuggestionRequest,
    };
    use pumpkin_plugin_api_v0_2::commands::{CommandHandler, CommandSuggestionHandler};
    use pumpkin_plugin_api_v0_2::permission::{Permission, PermissionChild, PermissionDefault, PermissionLevel};
    use pumpkin_plugin_api_v0_2::{
        Context, permissions, IpcMessage, Plugin, PluginId, PluginMetadata, Result, Server, register_plugin, scheduler,
    };

    use crate::commands::{self, COMMANDS, Out, permission};
    use crate::{activity, chunky, config, generation};

    struct ChunkyCarved;

    struct Execute;

    impl CommandHandler for Execute {
        async fn handle(&self, sender: CommandSender, server: Server, args: ConsumedArgs) -> Result<i32, CommandError> {
            let input = match args.get_value("args") {
                Arg::Simple(text) | Arg::Msg(text) => text,
                _ => String::new(),
            };
            commands::execute(Out::Sender(&sender), &server, &input).await;
            Ok(1)
        }
    }

    struct Suggest;

    impl CommandSuggestionHandler for Suggest {
        async fn suggest(&self, sender: CommandSender, server: Server, request: SuggestionRequest) -> CommandSuggestions {
            let last_start = request.remaining.rfind(' ').map_or(0, |i| i + 1);
            let last = &request.remaining[last_start..];
            let values = commands::suggest(Out::Sender(&sender), &server, &request.remaining)
                .await
                .into_iter()
                .map(|value| CommandSuggestion { value, tooltip: None })
                .collect();
            CommandSuggestions {
                start: request.start + u32::try_from(last_start).unwrap_or(0),
                length: u32::try_from(last.len()).unwrap_or(0),
                values,
            }
        }
    }

    fn register_permissions(context: &Context) {
        let op = PermissionDefault::Op(PermissionLevel::Two);
        let root = permission(None);
        let mut permissions = vec![Permission {
            node: root.clone(),
            description: "Use /chunky".into(),
            default: op,
            children: Vec::new(),
        }];
        for sub in COMMANDS {
            permissions.push(Permission {
                node: permission(Some(sub)),
                description: format!("Use /chunky {sub}"),
                default: op,
                children: vec![PermissionChild { node: root.clone(), value: true }],
            });
        }
        // `chunky.chunky` grants every subcommand except trim, as in Chunky's plugin.yml.
        let mut children = vec![PermissionChild { node: root, value: true }];
        children.extend(
            COMMANDS.iter().filter(|sub| **sub != "trim").map(|sub| PermissionChild { node: permission(Some(sub)), value: true }),
        );
        permissions.push(Permission {
            node: format!("{}:chunky.chunky", commands::PERMISSION_NAMESPACE),
            description: "Every Chunky command except trim".into(),
            default: PermissionDefault::Deny,
            children,
        });
        for permission in permissions {
            if let Err(error) = context.register_permission(&permission) {
                tracing::error!("Could not register permission {}: {error}", permission.node);
            }
        }
    }

    fn player_pause(server: &Server) {
        let worlds = commands::world_names(server);
        chunky::with(|c| c.worlds = worlds);
        let count = chunky::with(|c| c.config.player_pause_count()).unwrap_or(0);
        let players = i32::try_from(server.get_all_players().len()).unwrap_or(i32::MAX);
        if count > 0 && players >= count {
            let running: Vec<String> = chunky::with(|c| c.generation_tasks.keys().cloned().collect()).unwrap_or_default();
            for world in running {
                if crate::api::pause_task(&world) {
                    chunky::with(|c| {
                        if !c.player_paused.contains(&world) {
                            c.player_paused.push(world);
                        }
                    });
                }
            }
        } else {
            let paused = chunky::with(|c| c.player_paused.clone()).unwrap_or_default();
            for world in paused {
                if crate::api::continue_task(&world) || !crate::api::is_running(&world) {
                    chunky::with(|c| c.player_paused.retain(|w| *w != world));
                }
            }
        }
    }

    impl Plugin for ChunkyCarved {
        fn new() -> Self {
            Self
        }

        fn metadata(&self) -> PluginMetadata {
            PluginMetadata {
                name: commands::PERMISSION_NAMESPACE.into(),
                version: env!("CARGO_PKG_VERSION").into(),
                authors: vec!["wxundup".into()],
                description: env!("CARGO_PKG_DESCRIPTION").into(),
                dependencies: Vec::new(),
                permissions: [permissions::FS_READ_DATA, permissions::FS_WRITE_DATA]
                    .into_iter()
                    .map(str::to_string)
                    .chain(config::SYSTEM_PROPERTIES.iter().map(|name| format!("{}{name}", permissions::SYS_ENV_PREFIX)))
                    .collect(),
            }
        }

        async fn on_load(&self, context: Context) -> Result<()> {
            let folder = context.get_data_folder();
            if let Err(error) = std::fs::create_dir_all(&folder) {
                return Err(format!("could not create {folder}: {error}"));
            }
            config::set_data_dir(&folder);
            let server = context.get_server();
            let worlds = commands::world_names(&server);
            crate::rt::set_server(server);
            chunky::init(worlds.first().map_or("world", String::as_str));
            chunky::with(|c| c.worlds = worlds);
            register_permissions(&context);
            let command = Command::new(&["chunky".to_string(), "cy".to_string()], "Generates chunks").execute(Execute);
            let node =
                CommandNode::argument("args", &ArgumentType::String(StringType::Greedy)).execute(Execute).suggest(Suggest);
            context.register_command(command.then(node), permission(None)).await;

            let pause_ticks = 20 * u64::try_from(config::system_property_int("chunky.playerPauseInterval").unwrap_or(3).max(1)).unwrap_or(3);
            scheduler::schedule_repeating_task(pause_ticks, pause_ticks, |server| async move { player_pause(&server) });
            scheduler::schedule_repeating_task(600, 600, |server| async move { activity::tick(&server) });
            if chunky::with(|c| c.config.continue_on_restart).unwrap_or(false) {
                scheduler::schedule_delayed_task(1, |server| async move { commands::continue_on_restart(&server) });
            }
            Ok(())
        }

        async fn on_unload(&self, _context: Context) -> Result<()> {
            // Port of `Chunky.disable`: save, then pause every task.
            chunky::with(|c| {
                c.disabled = true;
                for task in c.generation_tasks.values() {
                    let mut task = generation::lock(task);
                    c.task_loader.save_task(&task);
                    task.stop(false);
                }
            });
            activity::save();
            crate::rt::clear_server();
            Ok(())
        }

        async fn handle_ipc_message(&self, sender: PluginId, message: IpcMessage) -> Result<IpcMessage, String> {
            let worlds = chunky::with(|c| c.worlds.clone()).unwrap_or_default();
            crate::api::handle(&sender, &message, &worlds)
        }
    }

    register_plugin!(ChunkyCarved);
}
