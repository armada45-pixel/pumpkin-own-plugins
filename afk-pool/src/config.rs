//! config.yml reading and 2.2.1's validation, free of host calls so it can be unit tested.
//!
//! Reads follow Bukkit's `getConfig()`: a missing (or, for numbers and booleans, wrongly typed) key falls back to the
//! config.yml bundled in the jar, so e.g. deleting `commands.command1.region-name` yields the bundled name, no warning.

use serde_yaml_ng::Value;
use std::collections::HashSet;

pub const DEFAULT_CONFIG: &str = include_str!("../resources/config.yml");

pub struct CommandConfig {
    pub key: String,
    pub region_name: String,
    pub interval: i64,
    pub command: Option<String>,
    pub title: Option<String>,
    pub enabled: bool,
    pub min: i32,
    pub max: i32,
    pub multiplier: f64,
}

#[derive(Default)]
pub struct Config {
    pub subtitle: String,
    pub entering_title: String,
    pub exiting_title: String,
    pub timer_enabled: bool,
    pub timer_format: String,
    pub commands: Vec<CommandConfig>,
    /// `warning` log lines for skipped entries.
    pub warnings: Vec<String>,
    /// `commands` is there but is not a section (the original's severe message).
    pub no_commands: bool,
}

fn path<'a>(cfg: &'a Value, keys: &[&str]) -> Option<&'a Value> {
    keys.iter()
        .try_fold(cfg, |v, k| v.get(*k))
        .filter(|v| !v.is_null())
}

fn string(v: &Value) -> Option<String> {
    match v {
        Value::String(s) => Some(s.clone()),
        Value::Number(n) => Some(n.to_string()),
        Value::Bool(b) => Some(b.to_string()),
        _ => None,
    }
}

pub fn parse(text: &str) -> Config {
    let user: Value = serde_yaml_ng::from_str(text).unwrap_or(Value::Null);
    let jar: Value = serde_yaml_ng::from_str(DEFAULT_CONFIG).unwrap_or(Value::Null);
    let str_at = |k: &[&str]| {
        path(&user, k)
            .and_then(string)
            .or_else(|| path(&jar, k).and_then(string))
    };
    let num_at = |k: &[&str]| {
        path(&user, k)
            .and_then(Value::as_f64)
            .or_else(|| path(&jar, k).and_then(Value::as_f64))
            .unwrap_or(0.0)
    };
    // `defaultIfEmpty` of the original; the bundled config holds the same texts as its hardcoded fallbacks.
    let text_at = |k: &[&str]| {
        str_at(k)
            .filter(|s| !s.is_empty())
            .or_else(|| path(&jar, k).and_then(string))
            .unwrap_or_default()
    };

    let mut out = Config {
        subtitle: text_at(&["subtitle"]),
        entering_title: text_at(&["entering-title"]),
        exiting_title: text_at(&["exiting-title"]),
        timer_enabled: path(&user, &["timer", "enabled"])
            .and_then(Value::as_bool)
            .unwrap_or(true),
        timer_format: text_at(&["timer", "format"]),
        ..Config::default()
    };

    let Some(commands) = path(&user, &["commands"]) else {
        // Bukkit sees the bundled section here, but lists no keys from it.
        return out;
    };
    let Some(commands) = commands.as_mapping() else {
        out.no_commands = true;
        return out;
    };
    for (key, entry) in commands {
        let Some(key) = string(key).filter(|_| !entry.is_null()) else {
            continue;
        };
        let at = |field| ["commands", key.as_str(), field];
        let region_name = str_at(&at("region-name")).unwrap_or_default();
        let interval = num_at(&at("interval")) as i64;
        if region_name.is_empty() {
            out.warnings.push(format!(
                "Command '{key}' has no region-name set, skipping it. Fix your config.yml."
            ));
            continue;
        }
        if interval <= 0 {
            out.warnings.push(format!(
                "Command '{key}' has an invalid interval ({interval}), skipping it. Interval must be a positive number of ticks."
            ));
            continue;
        }
        out.commands.push(CommandConfig {
            region_name,
            interval,
            command: str_at(&at("command")),
            title: str_at(&at("title")),
            enabled: path(&user, &at("enabled"))
                .or_else(|| path(&jar, &at("enabled")))
                .and_then(Value::as_bool)
                .unwrap_or(false),
            min: num_at(&at("min")) as i32,
            max: num_at(&at("max")) as i32,
            // An explicit default in the original, so the bundled value does not apply.
            multiplier: path(&user, &at("multiplier"))
                .and_then(Value::as_f64)
                .unwrap_or(1.0),
            key,
        });
    }
    out
}

/// `warnMissingRegions()`: one line per enabled command whose region is in no world; silent when no region is known.
pub fn missing_region_warnings<'a>(
    commands: impl IntoIterator<Item = &'a CommandConfig>,
    known: &HashSet<String>,
) -> Vec<String> {
    if known.is_empty() {
        return Vec::new();
    }
    commands
        .into_iter()
        .filter(|c| {
            c.enabled
                && !known.contains(&c.region_name)
                && !known.contains(&c.region_name.to_lowercase())
        })
        .map(|c| {
            format!(
                "WorldGuard region '{}' (from '{}') was not found in any loaded world. Rewards will never trigger until 'region-name' matches an existing WorldGuard region.",
                c.region_name, c.key
            )
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn skips_invalid_entries() {
        let c = parse(
            "commands:\n  a: {interval: 5}\n  b: {region-name: r, interval: 0}\n  c: {region-name: r, interval: '600'}\n  d: {region-name: r, interval: 20}\n",
        );
        assert_eq!(
            c.commands.iter().map(|c| &c.key[..]).collect::<Vec<_>>(),
            ["d"]
        );
        assert_eq!(c.commands[0].multiplier, 1.0);
        assert_eq!(
            c.warnings,
            [
                "Command 'a' has no region-name set, skipping it. Fix your config.yml.",
                "Command 'b' has an invalid interval (0), skipping it. Interval must be a positive number of ticks.",
                "Command 'c' has an invalid interval (0), skipping it. Interval must be a positive number of ticks.",
            ]
        );
    }

    #[test]
    fn bundled_defaults_fill_gaps() {
        let c = parse("subtitle: ''\ncommands:\n  command1: {enabled: true}\n");
        assert!(c.warnings.is_empty() && !c.no_commands && c.timer_enabled);
        assert_eq!(c.subtitle, "&7You are in the AFK Pool!");
        assert_eq!(c.timer_format, "&7Next reward in &e%time%");
        let one = &c.commands[0];
        assert_eq!(
            (&one.region_name[..], one.interval, one.max),
            ("afkpool-region1", 6000, 5)
        );
    }

    #[test]
    fn severe_only_when_commands_is_not_a_section() {
        assert!(parse("commands: nope").no_commands);
        assert!(!parse("subtitle: x").no_commands && parse("").commands.is_empty());
    }

    #[test]
    fn missing_regions() {
        let c = parse(DEFAULT_CONFIG);
        assert!(missing_region_warnings(&c.commands, &HashSet::new()).is_empty());
        let known = HashSet::from(["afkpool-region1".to_string()]);
        let w = missing_region_warnings(&c.commands, &known);
        assert_eq!(w.len(), 1);
        assert!(
            w[0].starts_with("WorldGuard region 'afkpool-region2' (from 'command2') was not found")
        );
    }
}
