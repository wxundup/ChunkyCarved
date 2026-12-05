# ChunkyCarved

<img src="icon.png" alt="ChunkyCarved icon" width="128">

ChunkyCarved pre-generates and trims chunks on [Pumpkin](https://github.com/Pumpkin-MC/Pumpkin) servers. It is a port of [Chunky](https://github.com/pop4959/Chunky) by pop4959 to Pumpkin's v0.2 WebAssembly plugin API. It has the same commands, shapes, patterns, messages, translations and task files.

## Requirements

- A Pumpkin build that loads v0.2 plugins. v0.2 support sits behind a cargo feature, so build the server with:

  ```sh
  cargo build --release -p pumpkin --features plugin-v0_2
  ```

  ChunkyCarved is built and tested against Pumpkin commit `76ef8ec3fbc70c0f613bfe2ffc6cd88bd226f902`.

## Install

1. Download `chunky_carved.wasm` from the [Pumpkin Market](https://market.pumpkinmc.org/plugin/LoYMvnq9-chunkycarved) (or `ppm install LoYMvnq9`), or build it, and copy it into the server's `plugins/` folder.
2. Pre-approve the plugin's permissions in `pumpkin.toml`. Without a console, Pumpkin refuses to load a plugin whose permissions nobody approved:

   ```toml
   [plugins.overrides."ChunkyCarved"]
   allowed_permissions = [
     "fs.read.data", "fs.write.data",
     "sys.env.chunky.sampleInterval", "sys.env.chunky.autoSaveInterval",
     "sys.env.chunky.playerPauseInterval", "sys.env.chunky.ringWidth",
     "sys.env.chunky.ringSplit", "sys.env.chunky.ringAlternating",
     "sys.env.chunky.stripWidth", "sys.env.chunky.maxWorkingCount",
   ]
   ```

   The plugin reads and writes only its own data folder, `plugins/data/ChunkyCarved/`. The `sys.env` entries let it read the tuning variables listed below and nothing else.
3. Start the server and run `/chunky help`.

## Commands

`/chunky` has the alias `/cy`. Running it without a subcommand shows help.

| Command | What it does |
| --- | --- |
| `/chunky start [world] [shape] [centerX] [centerZ] [radius] [radiusZ]` | Starts generating the selection. If a paused task exists for the world, asks you to `continue` or `confirm`. |
| `/chunky pause [world]` | Pauses running tasks and saves their progress. |
| `/chunky continue [world]` | Continues saved tasks. |
| `/chunky cancel [world]` | Stops and deletes running or saved tasks, after `/chunky confirm`. |
| `/chunky confirm` | Runs the action waiting for confirmation. Pending actions expire after one minute. |
| `/chunky world <world>` | Sets the target world. Players can omit the world to pick their own. |
| `/chunky worldborder [world]` | Sets the center and radius from the world border. |
| `/chunky center [x] [z]` | Sets the center block. Players can omit both values to use their position. |
| `/chunky spawn` | Sets the center to the world spawn. |
| `/chunky radius <radius> [radiusZ]` | Sets the radius. `+n` and `-n` add to or subtract from the current value. |
| `/chunky corners <x1> <z1> <x2> <z2>` | Sets the selection from two corners. |
| `/chunky shape <shape>` | `square`, `rectangle`, `circle`, `ellipse`, `diamond`, `triangle`, `pentagon`, `hexagon` or `star`. |
| `/chunky pattern <pattern> [value]` | `ring` (default), `region`, `concentric`, `loop`, `spiral`, `strip`, `world`, or `csv <file>`. |
| `/chunky selection` | Shows the current selection. |
| `/chunky progress` | Shows the progress of running tasks. |
| `/chunky limit <rate>` | Caps generation at this many chunks per second. `0` removes the cap. |
| `/chunky silent` | Toggles progress messages in the console. |
| `/chunky quiet <seconds>` | Sets how often progress is printed. |
| `/chunky trim [world] [shape] [centerX] [centerZ] [radius] [radiusZ] [inside\|outside] [filters]` | Deletes chunks outside (default) or inside the selection, after `/chunky confirm`. |
| `/chunky debug map` | Writes a PNG of generated chunks to `plugins/data/ChunkyCarved/debug/`. |
| `/chunky reload [config\|tasks]` | Reloads `config.json`, or the saved task files. |
| `/chunky help [page]` | Lists the commands. |

Numbers accept the suffixes `c` (chunks, ×16), `r` (regions, ×512) and `k` (×1000). For example, `/chunky radius 5k` sets a radius of 5000 blocks.

Trim takes two filters, which you can combine:

- `inhabited=<max>`, `inhabited=<min>..<max>` and `inhabited=<min>..` delete only chunks where players spent a time inside that range. Times are ticks, or a number followed by `s`, `m`, `h` or `d`. A bare number after `inside` or `outside` is shorthand for `inhabited=<max>`.
- `unmodified=<time>` deletes only chunks that have not changed within that time, for example `unmodified=30d`.

The `csv` pattern reads `plugins/data/ChunkyCarved/<file>.csv`, one `x,z` chunk coordinate per line. The `world` pattern regenerates every chunk that already exists in the selection and saves the list as `<world>.csv`.

## Permissions

Pumpkin requires plugin permissions to carry the plugin name, so Chunky's `chunky.command.start` becomes `ChunkyCarved:chunky.command.start`.

| Node | Default |
| --- | --- |
| `ChunkyCarved:chunky.command` | Operators (level 2). Needed to run `/chunky` at all. |
| `ChunkyCarved:chunky.command.<subcommand>` | Operators (level 2). One node per subcommand. |
| `ChunkyCarved:chunky.chunky` | Nobody. Grants every subcommand except `trim`, as in Chunky. |

## Configuration

`plugins/data/ChunkyCarved/config.json` uses the same fields as Chunky's `config.json` on Fabric:

| Field | Default | Meaning |
| --- | --- | --- |
| `language` | `en` | One of the 28 bundled languages. |
| `continueOnRestart` | `false` | Continues saved tasks when the server starts. |
| `forceLoadExistingChunks` | `false` | Loads chunks that already exist instead of skipping them. |
| `silent` | `false` | Hides progress messages. |
| `updateInterval` | `1` | Seconds between progress messages. |
| `playerPauseCount` | unset | Pauses tasks while at least this many players are online, and continues them when fewer are. |

A host can cap the radius players may start with by writing `radius-limit=<blocks>` to `plugins/data/ChunkyCarved/.chunky.properties`.

### Tuning

Chunky reads JVM system properties. ChunkyCarved reads environment variables with the same names and defaults:

| Variable | Default | Meaning |
| --- | --- | --- |
| `chunky.maxWorkingCount` | `64` | Chunks loaded at the same time. |
| `chunky.sampleInterval` | `30` | Seconds of history used for the rate and ETA. |
| `chunky.autoSaveInterval` | `60` | Seconds between task saves. |
| `chunky.playerPauseInterval` | `3` | Seconds between player count checks. |
| `chunky.ringWidth`, `chunky.ringSplit`, `chunky.ringAlternating` | `64`, `false`, `false` | Ring pattern layout. |
| `chunky.stripWidth` | `64` | Strip pattern width. |

The names contain dots, so the simplest place to set them is the plugin override:

```toml
[plugins.overrides."ChunkyCarved".environment]
"chunky.maxWorkingCount" = "32"
```

## Plugin API

Other plugins talk to ChunkyCarved over Pumpkin IPC. Send a JSON object to the plugin `ChunkyCarved`; the reply is JSON.

| Request | Reply |
| --- | --- |
| `{"action":"version"}` | `0` |
| `{"action":"isRunning","world":"overworld"}` | `true` or `false` |
| `{"action":"startTask","world":"overworld","shape":"square","centerX":0,"centerZ":0,"radiusX":500,"radiusZ":500,"pattern":"region"}` | `true` if a task started |
| `{"action":"pauseTask","world":"overworld"}` | `true` if a task was running |
| `{"action":"continueTask","world":"overworld"}` | `true` if a saved task continued |
| `{"action":"cancelTask","world":"overworld"}` | `true` if a running task was cancelled |
| `{"action":"subscribe"}` / `{"action":"unsubscribe"}` | `true` |

A subscribed plugin receives each event through its own `handle_ipc_message`. The events carry the fields of Chunky's `GenerationStartEvent`, `GenerationProgressEvent` and `GenerationCompleteEvent`:

```json
{"event":"generationComplete","world":"minecraft:overworld","shape":"circle","centerX":0.0,"centerZ":0.0,
 "radiusX":64.0,"radiusZ":64.0,"pattern":"concentric","owner":null,"chunks":81,"time":30,"reason":"COMPLETED"}
```

## Differences from Chunky

Pumpkin runs plugins in a WebAssembly sandbox and has its own server API, so a few things work differently:

- Worlds are named by dimension key, such as `minecraft:overworld`, as in Chunky's Fabric build. `overworld` and `the_nether` work as short names. Pumpkin gives every dimension the same folder name, so the key is the only unique name.
- The plugin cannot open region files. Trim deletes chunks one at a time through Pumpkin's chunk API, and it skips chunks that are loaded, such as chunks near players. An outside trim finds regions from the activity index described below and by scanning outward from the selection center and the world spawn. The scan stops after 8 rings of regions with no chunks.
- Region files keep no record the plugin can read of when a chunk last changed. For `unmodified`, ChunkyCarved keeps its own activity index in `plugins/data/ChunkyCarved/activity/`. The index records chunks within view distance of a player (checked every 30 seconds) and chunks the plugin generates. A chunk with no entry counts as last changed when tracking began, which is when the plugin first loaded on that world.
- `/chunky debug map` can tell only whether a chunk exists, so every chunk counts as "Full" or "Not generated". Selections wider than 4096 chunks sample one chunk per pixel, and both counts start with `~`.
- `tasks.log` timestamps are UTC, since the sandbox has no time zone.
- Not ported: bStats metrics, the WorldBorder plugin integration (`/chunky border` belongs to the separate ChunkyBorder add-on), and Chunky's change to `pause-when-empty-seconds`, which Pumpkin does not have.

## Building

```sh
rustup target add wasm32-wasip3
cargo build --release                         # target/wasm32-wasip3/release/chunky_carved.wasm
cargo test --target "$(rustc -vV | sed -n 's/host: //p')"
```

The tests include ports of Chunky's shape, iterator, total and boundary tests, its Hilbert curve table and its region cache test.

## Credits and license

Chunky is written by pop4959 and contributors. The translations in `src/lang/` come from Chunky's Crowdin project.

Chunky is licensed under GPL-3.0, and ChunkyCarved is a port of it, so ChunkyCarved is licensed under GPL-3.0 as well. See [LICENSE](LICENSE).
