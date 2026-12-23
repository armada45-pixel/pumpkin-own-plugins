//! AfkPool: rewards players who stand in a WorldGuard region. Rust port of AfkPool 2.2.1 by kmaba (MIT);
//! see README.md for the differences.

mod config;
mod regions;

use config::{CommandConfig, DEFAULT_CONFIG};
use pumpkin_plugin_api::{
    Context, EventHandler, EventRef, Player, Plugin, PluginMetadata, Result, Server,
    command::{
        Arg, ArgumentType, Command, CommandError, CommandNode, CommandSender, CommandSuggestion,
        CommandSuggestions, ConsumedArgs, StringType, SuggestionRequest,
    },
    commands::{CommandHandler, CommandSuggestionHandler},
    events::{EventPriority, PlayerLeaveEvent, PlayerMoveEvent},
    permission::{Permission, PermissionDefault, PermissionLevel},
    permissions::{FS_READ_DATA, FS_WRITE_DATA},
    register_plugin,
    scheduler::{cancel_task, schedule_delayed_task, schedule_repeating_task},
    server::CommandSender as ServerSender,
    text::TextComponent,
};
use std::{
    collections::{HashMap, HashSet},
    sync::{Arc, Mutex},
    time::{SystemTime, UNIX_EPOCH},
};
use tracing::{error, info, warn};

const VERSION: &str = env!("CARGO_PKG_VERSION");
const LINE: &str = "--------------------------------";

#[derive(Default)]
struct State {
    data_dir: String,
    commands: Vec<Arc<CommandConfig>>,
    subtitle: String,
    entering_title: String,
    exiting_title: String,
    timer_enabled: bool,
    timer_format: String,
    /// Player names inside each command's region, by command key.
    players_in_regions: HashMap<String, HashSet<String>>,
    next_reward_ms: HashMap<String, i64>,
    tasks: Vec<u32>,
}

static STATE: Mutex<Option<State>> = Mutex::new(None);

fn with_state<R>(f: impl FnOnce(&mut State) -> R) -> R {
    f(STATE
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get_or_insert_with(State::default))
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as i64)
}

/// `Math.random()` stand-in: xorshift seeded from the clock.
fn random() -> f64 {
    static SEED: Mutex<u64> = Mutex::new(0);
    let mut s = SEED.lock().unwrap_or_else(|e| e.into_inner());
    if *s == 0 {
        *s = (now_ms() as u64) | 1;
    }
    *s ^= *s << 13;
    *s ^= *s >> 7;
    *s ^= *s << 17;
    (*s >> 11) as f64 / (1u64 << 53) as f64
}

fn save_default_config(dir: &str) {
    let file = format!("{dir}/config.yml");
    if !std::path::Path::new(&file).exists() {
        let _ = std::fs::create_dir_all(dir);
        if let Err(e) = std::fs::write(&file, DEFAULT_CONFIG) {
            error!("Could not save the default config.yml: {e}");
        }
    }
}

/// `reload()` of the original: re-reads config.yml, clears the runtime state and reports config problems.
fn load_config(server: &Server) {
    let dir = with_state(|s| s.data_dir.clone());
    let text = std::fs::read_to_string(format!("{dir}/config.yml")).unwrap_or_default();
    let cfg = config::parse(&text);
    for line in &cfg.warnings {
        warn!("{line}");
    }
    if cfg.no_commands {
        error!("No commands found in the config.yml file.");
    }
    let known = server
        .get_all_worlds()
        .iter()
        .flat_map(|w| regions::region_ids(&dir, &w.get_name()))
        .collect();
    for line in config::missing_region_warnings(&cfg.commands, &known) {
        warn!("{line}");
    }
    with_state(|s| {
        s.players_in_regions = cfg
            .commands
            .iter()
            .map(|c| (c.key.clone(), HashSet::new()))
            .collect();
        s.next_reward_ms.clear();
        s.subtitle = cfg.subtitle;
        s.entering_title = cfg.entering_title;
        s.exiting_title = cfg.exiting_title;
        s.timer_enabled = cfg.timer_enabled;
        s.timer_format = cfg.timer_format;
        s.commands = cfg.commands.into_iter().map(Arc::new).collect();
    });
}

fn start_tasks() {
    let (commands, timer) = with_state(|s| (s.commands.clone(), s.timer_enabled));
    let mut ids = Vec::new();
    for c in commands.into_iter().filter(|c| c.enabled) {
        with_state(|s| {
            s.next_reward_ms
                .insert(c.key.clone(), now_ms() + c.interval * 50)
        });
        ids.push(schedule_repeating_task(
            1,
            c.interval as u64,
            move |server| {
                let c = c.clone();
                async move { execute_command_for_region(&server, &c).await }
            },
        ));
    }
    let rewards = ids.len();
    if timer {
        ids.push(schedule_repeating_task(20, 20, |server| async move {
            update_reward_timers(&server)
        }));
    }
    info!(
        "Scheduled {rewards} reward task(s) and {} countdown task ({} total).",
        if timer { "the" } else { "no" },
        ids.len()
    );
    with_state(|s| s.tasks = ids);
}

fn stop_tasks() {
    for id in with_state(|s| std::mem::take(&mut s.tasks)) {
        cancel_task(id);
    }
}

fn format(text: &str) -> TextComponent {
    TextComponent::from_legacy_string_with_code(text, '&')
}

fn send_title(player: &Player, title: &str, subtitle: Option<&str>) {
    player.send_title_animation(10, 70, 20);
    player.show_title(format(title));
    if let Some(sub) = subtitle {
        player.show_subtitle(format(sub));
    }
}

fn in_region(player: &Player, region: &str) -> bool {
    let dir = with_state(|s| s.data_dir.clone());
    regions::in_region(
        &dir,
        &player.get_world().get_name(),
        player.get_position(),
        region,
    )
}

async fn execute_command_for_region(server: &Server, c: &CommandConfig) {
    with_state(|s| {
        s.next_reward_ms
            .insert(c.key.clone(), now_ms() + c.interval * 50)
    });
    for player in server.get_all_players() {
        let name = player.get_name();
        if in_region(&player, &c.region_name) {
            let first = with_state(|s| {
                s.players_in_regions
                    .entry(c.key.clone())
                    .or_default()
                    .insert(name)
            });
            if first {
                let sub = with_state(|s| s.subtitle.clone());
                send_title(&player, c.title.as_deref().unwrap_or(""), Some(&sub));
            }
            execute_command_for_player(&player, c).await;
        } else {
            with_state(|s| {
                s.players_in_regions
                    .entry(c.key.clone())
                    .or_default()
                    .remove(&name)
            });
        }
    }
}

fn update_reward_timers(server: &Server) {
    let now = now_ms();
    let (commands, next, format_str) = with_state(|s| {
        (
            s.commands.clone(),
            s.next_reward_ms.clone(),
            s.timer_format.clone(),
        )
    });
    for player in server.get_all_players() {
        let soonest = commands
            .iter()
            .filter(|c| c.enabled)
            .filter_map(|c| {
                next.get(&c.key)
                    .copied()
                    .filter(|n| *n > now)
                    .map(|n| (c, n))
            })
            .filter(|(c, _)| in_region(&player, &c.region_name))
            .map(|(_, n)| n)
            .min();
        if let Some(at) = soonest {
            player.show_actionbar(format(
                &format_str.replace("%time%", &format_duration(at - now)),
            ));
        }
    }
}

/// `Countdown.formatDuration`: m:ss, or h:mm:ss from one hour, rounded up to whole seconds.
fn format_duration(ms: i64) -> String {
    let total = ((ms + 999) / 1000).max(0);
    let (h, m, s) = (total / 3600, total % 3600 / 60, total % 60);
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m}:{s:02}")
    }
}

async fn execute_command_for_player(player: &Player, c: &CommandConfig) {
    if !c.enabled {
        return;
    }
    let mut value = c.min + (random() * f64::from(c.max - c.min + 1)) as i32;
    if player.has_permission("afkpool.bonus".into()).await {
        value *= c.multiplier as i32;
    }
    let cmd = c
        .command
        .clone()
        .unwrap_or_default()
        .replace("%p", &player.get_name())
        .replace("%m", &value.to_string());
    // Next tick, from the console, like the original's runNextTick(dispatchCommand).
    schedule_delayed_task(1, move |server| async move {
        server.execute_command(cmd, ServerSender::Console).await
    });
    let sub = with_state(|s| s.subtitle.clone());
    send_title(
        player,
        &c.title
            .clone()
            .unwrap_or_default()
            .replace("%m", &value.to_string()),
        Some(&sub),
    );
}

// ---- events ----

struct MoveHandler;
impl EventHandler<PlayerMoveEvent> for MoveHandler {
    async fn handle(&self, _server: Server, event: EventRef<'_, PlayerMoveEvent>) {
        let Ok(event) = event.get() else { return };
        let player = &event.player;
        let name = player.get_name();
        let commands = with_state(|s| s.commands.clone());
        for c in commands {
            let inside = in_region(player, &c.region_name);
            let (changed, title) = with_state(|s| {
                let set = s.players_in_regions.entry(c.key.clone()).or_default();
                if inside {
                    (set.insert(name.clone()), s.entering_title.clone())
                } else {
                    (set.remove(&name), s.exiting_title.clone())
                }
            });
            if changed {
                send_title(player, &title, None);
            }
        }
    }
}

struct LeaveHandler;
impl EventHandler<PlayerLeaveEvent> for LeaveHandler {
    async fn handle(&self, _server: Server, event: EventRef<'_, PlayerLeaveEvent>) {
        let Ok(event) = event.get() else { return };
        let name = event.player.get_name();
        with_state(|s| {
            s.players_in_regions.values_mut().for_each(|set| {
                set.remove(&name);
            })
        });
    }
}

// ---- /AfkPool ----

fn legacy(s: &str) -> TextComponent {
    TextComponent::from_legacy_string(s)
}

const USE_PERMISSION: &str = "AfkPool:afkpool.use";
const USAGE: &str = "/AfkPool <help|reload|test|values>";

struct Cmd {
    with_args: bool,
}

impl CommandHandler for Cmd {
    async fn handle(
        &self,
        sender: CommandSender,
        server: Server,
        args: ConsumedArgs,
    ) -> Result<i32, CommandError> {
        let words: Vec<String> = if self.with_args {
            match args.get_value("args") {
                Arg::Simple(s) | Arg::Msg(s) => s.split_whitespace().map(str::to_string).collect(),
                _ => vec![],
            }
        } else {
            vec![]
        };
        let say = |s: &str| sender.send_message(legacy(s));
        let sub = if let [one] = words.as_slice() {
            one.to_lowercase()
        } else {
            String::new()
        };
        match sub.as_str() {
            "help" => {
                say(LINE);
                say("§a/AfkPool reload - Reloads config, also restarts the plugin.");
                say("§a/AfkPool test - Give tester things set in the config");
                say("§a/AfkPool values - Shows values of the config");
                say("§a/AfkPool version - Shows the version number");
                say(
                    "§6§lTIP: §r§9Use '/AfkPool' shortcut '/ap' for easier access to the plugins commands",
                );
                say(LINE);
            }
            "version" => {
                // shortcut: the Spigot update check is not ported, so the "version on Spigot" is unknown ("null",
                // as the original prints when its check fails).
                say(LINE);
                say(&format!("§6The version you have installed is §e{VERSION}"));
                say("§6The version on Spigot is §enull");
                say("§cYou are not on the latest version!");
                say(LINE);
            }
            "reload" => {
                let dir = with_state(|s| s.data_dir.clone());
                save_default_config(&dir);
                stop_tasks();
                load_config(&server);
                start_tasks();
                say(LINE);
                say("§2Config reloaded!");
                say(LINE);
            }
            "test" => {
                // Original: Bukkit.getPlayer(sender name), a console sender fails with an exception. Here: nothing.
                if let Some(player) = sender.as_player() {
                    let commands = with_state(|s| s.commands.clone());
                    // The original sleeps 500 ms (10 ticks) between commands on the main thread; schedule instead.
                    for (i, c) in commands.into_iter().filter(|c| c.enabled).enumerate() {
                        let player = player.get_name();
                        schedule_delayed_task(1 + 10 * i as u64, move |server| async move {
                            if let Some(p) = server.get_player_by_name(&player) {
                                execute_command_for_player(&p, &c).await;
                            }
                        });
                    }
                }
            }
            "values" => {
                say(LINE);
                for c in with_state(|s| s.commands.clone()) {
                    let opt = |o: &Option<String>| o.clone().unwrap_or_else(|| "null".into());
                    say(&format!("§9Command: §6{}", c.key));
                    say(&format!("§9region-name: §6{}", c.region_name));
                    say(&format!("§9command: §6{}", opt(&c.command)));
                    say(&format!("§9title: §6{}", opt(&c.title)));
                    say(&format!("§9enabled: {}", c.enabled));
                    say(&format!("§9interval: §a{}", c.interval));
                    say(&format!("§9min: §f{}", c.min));
                    say(&format!("§9max: §f{}", c.max));
                    say(&format!("§9multiplier: §f{}", java_double(c.multiplier)));
                    say(LINE);
                }
                let tasks = with_state(|s| s.tasks.len());
                say(&format!("§9scheduled-tasks: §f{tasks}"));
            }
            // Bukkit prints the usage from plugin.yml when onCommand returns false.
            _ => say(USAGE),
        }
        Ok(1)
    }
}

/// `String.valueOf(double)`: always has a decimal point.
fn java_double(v: f64) -> String {
    if v.fract() == 0.0 && v.abs() < 1e7 {
        format!("{v:.1}")
    } else {
        v.to_string()
    }
}

/// Bukkit has no tab completer for this command, so it completes online player names.
struct PlayerNames;
impl CommandSuggestionHandler for PlayerNames {
    async fn suggest(
        &self,
        _sender: CommandSender,
        server: Server,
        request: SuggestionRequest,
    ) -> CommandSuggestions {
        let start = request.input.rfind(' ').map_or(0, |i| i + 1);
        let prefix = request.input[start..].to_lowercase();
        let values = server
            .get_all_players()
            .into_iter()
            .map(|p| p.get_name())
            .filter(|n| n.to_lowercase().starts_with(&prefix))
            .map(|value| CommandSuggestion {
                value,
                tooltip: None,
            })
            .collect();
        CommandSuggestions {
            start: start as u32,
            length: (request.input.len() - start) as u32,
            values,
        }
    }
}

struct AfkPool;

impl Plugin for AfkPool {
    fn new() -> Self {
        AfkPool
    }

    fn metadata(&self) -> PluginMetadata {
        PluginMetadata {
            name: "AfkPool".into(),
            version: VERSION.into(),
            authors: vec!["kmaba".into()],
            // Same text as the original plugin.yml.
            description: "A plugin that rewards AFK players in a specific region".into(),
            // The original depends on WorldGuard, a Java plugin the Wasm host cannot see (see HOST-API.md).
            dependencies: vec![],
            permissions: vec![FS_READ_DATA.into(), FS_WRITE_DATA.into()],
        }
    }

    async fn on_load(&self, context: Context) -> Result<()> {
        with_state(|s| s.data_dir = context.get_data_folder());
        context.register_permission(&Permission {
            node: "afkpool.bonus".into(),
            description: "Allows the player to receive multiplied rewards".into(),
            default: PermissionDefault::Deny,
            children: vec![],
        })?;
        // afkpool.use is not declared in the original plugin.yml: Bukkit treats it as op-only.
        context.register_permission(&Permission {
            // The host prefixes "AfkPool:" to a command permission without ':', so that is the node to declare.
            node: USE_PERMISSION.into(),
            description: String::new(),
            default: PermissionDefault::Op(PermissionLevel::One),
            children: vec![],
        })?;
        context.register_event_handler::<PlayerMoveEvent, _>(
            MoveHandler,
            EventPriority::Normal,
            false,
        );
        context.register_event_handler::<PlayerLeaveEvent, _>(
            LeaveHandler,
            EventPriority::Normal,
            false,
        );
        // Bukkit matches command names case-insensitively; the lowercase name stands in for that.
        let command = Command::new(
            &["AfkPool".into(), "afkpool".into(), "ap".into()],
            "Triggers events with in AfkPool and shows the values, permission is afkpool.use",
        );
        let command = command
            .then(
                CommandNode::argument("args", &ArgumentType::String(StringType::Greedy))
                    .suggest(PlayerNames)
                    .execute(Cmd { with_args: true }),
            )
            .execute(Cmd { with_args: false });
        context
            .register_command(command, USE_PERMISSION.into())
            .await;
        info!("AfkPool Version {VERSION} enabled.");
        let dir = with_state(|s| s.data_dir.clone());
        save_default_config(&dir);
        load_config(&context.get_server());
        start_tasks();
        Ok(())
    }

    async fn on_unload(&self, _context: Context) -> Result<()> {
        stop_tasks();
        info!("AfkPool Disabled");
        Ok(())
    }
}

register_plugin!(AfkPool);
