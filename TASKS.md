# ChunkyCarved tasks

Goal: port every Chunky feature to a Pumpkin v0.2 Wasm plugin, publish on GitHub, list on the Pumpkin Market.

## Core
- [x] Selection builder (center, radius, radiusZ, shape, pattern, rate limit, spawn, worldborder)
- [x] Shapes: square, rectangle, circle, ellipse (oval alias), diamond, triangle, pentagon, hexagon, star
- [x] Patterns: concentric, loop, spiral, csv, region, world, strip, ring (resume from count)
- [x] Input parsing (c/r/k suffixes, +/- radius, world limit 3e7), number formatting
- [x] Translator with all 28 languages, `%s`, `%n$s`, `%%`, `&` colour codes
- [x] config.json (language, continueOnRestart, forceLoadExistingChunks, silent, updateInterval, playerPauseCount)
- [x] `.chunky.properties` radius-limit
- [x] Task persistence `tasks/<world>.properties`, autosave every 60 s, `tasks.log`
- [x] Generation task: shape filter, region cache, force-load-existing, 64 working, rate limiter, progress/ETA, owner message
- [x] Player pause count, continue on restart
- [x] Trim (inside/outside, inhabited and unmodified filters, confirm)
- [x] Debug map PNG
- [x] IPC API (version, isRunning, start, pause, continue, cancel, events)
- [x] Tuning env vars matching Chunky's system properties
- [x] Background tasks so commands answer while generation runs (Pumpkin admits one call per plugin)

## Commands (`/chunky`, `/cy`)
- [x] start, pause, continue, cancel, confirm, world, worldborder, center, spawn, radius, corners
- [x] shape, pattern, selection, silent, quiet, limit, progress, reload, help, trim, debug
- [x] Permissions `chunky.command.<sub>`, `chunky.chunky`; tab completion

## Verification
- [x] Unit tests ported from Chunky (TotalTest, BoundaryTest, ConstructorTest, ShapeTest, RegionCacheTest, Hilbert table)
- [x] Runtime test on a Pumpkin server built with `plugin-v0_2` (console commands, generation, pause/continue/cancel, restart, trim, debug map, languages, IPC)
- [x] Runtime test with a connected player, using a stdin-driven mode added to Pumpkin's headless client bot: owner start/finish messages, player pause and continue, center/world from the player, tab completion (subcommands, shapes, patterns, worlds, trim inside/outside and filters), non-op and level 1 denied, level 2 allowed. `chunky.chunky` can't be granted on Pumpkin, which has no per-player permission grants.
- [x] Paused `world` scan resumes as `world` and scans again (server test); scans yield every 16 regions so commands answer during them
- [x] Sol review, code review (fixes applied; upstream-faithful findings left as Chunky behaves)

## Release
- [x] README
- [x] LICENSE: GPL-3.0 (user chose it over MIT because Chunky is GPL-3.0)
- [x] Icon from the user (`icon.png`)
- [x] Public GitHub repo, push: https://github.com/wxundup/ChunkyCarved
- [x] Pumpkin Market listing: https://market.pumpkinmc.org/plugin/LoYMvnq9-chunkycarved (v1.0.0, submitted, under staff review)
