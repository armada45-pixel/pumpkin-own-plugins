# AfkPool (Rust / Pumpkin)

Rust port of [AfkPool](https://github.com/kmaba/AfkPool) 2.2.1 by kmaba ("AFK Pool/Lake/Room/Pit Rewards"),
built as a Pumpkin Wasm plugin. MIT licensed like the original (see `LICENSE`).
Upstream has no published 2.2.1 release or tag yet: this follows commit
[`3da05fd`](https://github.com/kmaba/AfkPool/commit/3da05fd), one commit after `v2.2.0`.
Status: built and unit tested, not yet tested on a server. Region lookup needs host support, see `HOST-API.md`.

## What players and admins see (checklist)

- Plugin name `AfkPool`, version `2.2.1`, author kmaba, description "A plugin that rewards AFK players in a specific region".
- Command `/AfkPool` (alias `/ap`), permission `afkpool.use` (not declared in the original plugin.yml: op-only),
  description and usage `/AfkPool <help|reload|test|values>`.
  - no arguments, or anything else: prints the usage line.
  - `help`: the `----` bordered help text with the `/ap` tip.
  - `version`: installed version; the Spigot version line is a stand-in (see differences).
  - `reload`: writes `config.yml` back if missing, re-reads it, restarts all timers in place, prints `Config reloaded!`.
  - `test`: gives the caller every enabled reward, 0.5 s apart.
  - `values`: every loaded command block with its colours, then `scheduled-tasks: <n>`.
- Permission `afkpool.bonus` (default false): rewards are multiplied by `(int) multiplier`.
- `config.yml`: same file name, keys, defaults and comments (`subtitle`, `entering-title`, `exiting-title`,
  `timer.enabled/format`, `commands.<key>.region-name/interval/command/title/enabled/min/max/multiplier`).
  `%p` and `%m` in `command`, `%m` in `title`, `%time%` in `timer.format`; `&` colour codes.
  Missing keys fall back to the bundled config, as Bukkit's `getConfig()` does; empty titles, subtitle and timer
  format use their default texts.
- Config warnings on load: an entry with no `region-name`, or an `interval` of 0 or less (or not a number), is
  skipped with a warning; an enabled entry whose region is in no world gets a warning.
- Log: `AfkPool Version 2.2.1 enabled.`, `Scheduled <n> reward task(s) and the|no countdown task (<m> total).`,
  `AfkPool Disabled` (on unload, not on reload).
- Rewards: every `interval` ticks (first run after 1 tick) each online player standing in the command's region gets
  `command` run from the console one tick later, plus a title (fade 10/70/20) and the subtitle.
- Entering or leaving a region on the next move shows `entering-title` / `exiting-title`.
- Action bar `timer.format` every second with the time to the soonest reward of the regions the player is in.

## Differences inside

- **Regions (blocker)**: the original asks WorldGuard; the port reads a copy of WorldGuard's `regions.yml` from its
  own data folder (`<data>/WorldGuard/worlds/<world>/regions.yml`), 10 s cache. Poly2d uses a plain ray-cast.
  See `HOST-API.md`. The plugin does not declare WorldGuard as a dependency for the same reason.
- **Data folder**: a Wasm plugin's folder is `plugins/data/AfkPool/`, not `plugins/AfkPool/`; copy the live
  `config.yml` there (the port writes the shipped default if the file is missing).
- **Update checker and bStats removed**: no network access is requested. `/afkpool version` prints
  `The version on Spigot is null` and "not on the latest version", which is what the original prints when its
  check fails. So 2.2.1's startup lines `You are running the latest AfkPool version (<v>).` and
  `A different AfkPool version (<v>) is available on SpigotMC; you are running <v>.` are never logged.
- **`/afkpool test`**: the original sleeps 500 ms per reward on the main thread; the port schedules each reward
  10 ticks apart. From the console the original throws; the port does nothing.
- **Region warning**: the known regions come from the `regions.yml` copies; with no copy there is no warning (and no
  `Could not verify configured regions` line, which the original logs when WorldGuard throws).
- **Command permission node**: the host names a command's permission `AfkPool:afkpool.use`, so that is the node
  declared (op by default) and the one to grant; a plain `afkpool.use` grant does nothing.
- **Async**: handlers and timers run as async tasks on the v0.2 plugin API.
- **Commands are matched case-sensitively** by the host, so `afkpool` is registered next to `AfkPool` and `ap`.
- **Tab-complete**: the original has none (Bukkit completes online player names); the port suggests the same names.
- Config is parsed with serde_yaml_ng and read with Bukkit's rules (`multiplier` default 1.0).
  Command blocks keep config order (the original uses a hash map).
- Region membership is keyed by player name instead of the player object.

## Server requirements

- Pumpkin with the v0.2 Wasm plugin API (0.3.0); allow the unsigned build in `pumpkin.toml`:

  ```toml
  [plugins.overrides.AfkPool]
  allow_unsigned = true
  ```
- Something that provides regions (see above).

## Build

```
# needs a Pumpkin 0.3.0 checkout in ../Pumpkin: the workspace's pinned revision still has the old v0.1 API
cargo build --release -p afk-pool --config 'patch."https://github.com/Pumpkin-MC/Pumpkin".pumpkin-plugin-api.path="../Pumpkin/crates/pumpkin-plugin-api"'
cargo test -p afk-pool --target x86_64-unknown-linux-gnu --config '<same patch>'
```
