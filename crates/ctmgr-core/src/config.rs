//! `config.toml` (SPEC section 4): scalar settings driven by one `SETTINGS`
//! table, plus the `[[registry]]` list and `[ignore]`. Writes go through
//! `toml_edit`, so comments and hand edits survive.

use std::fs;
use std::path::PathBuf;
use std::time::Duration;

use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use toml_edit::{ArrayOfTables, DocumentMut, Item, Table};

use crate::paths;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct RegistryConfig {
    pub name: String,
    pub url: String,
    #[serde(default)]
    pub namespace: Option<String>,
    #[serde(default)]
    pub id: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Ignore {
    #[serde(default)]
    pub skills: Vec<String>,
    #[serde(default)]
    pub personas: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Config {
    #[serde(default)]
    pub default_registry: Option<String>,
    #[serde(default = "default_agents")]
    pub agents: String,
    #[serde(default = "default_link")]
    pub link: String,
    #[serde(default = "default_fetch")]
    pub fetch_interval: String,
    #[serde(default)]
    pub update_auto: bool,
    #[serde(default, rename = "registry")]
    pub registries: Vec<RegistryConfig>,
    #[serde(default)]
    pub ignore: Ignore,
}

fn default_agents() -> String {
    "auto".into()
}
fn default_link() -> String {
    "symlink".into()
}
fn default_fetch() -> String {
    "10m".into()
}

impl Default for Config {
    fn default() -> Self {
        Config {
            default_registry: None,
            agents: default_agents(),
            link: default_link(),
            fetch_interval: default_fetch(),
            update_auto: false,
            registries: Vec::new(),
            ignore: Ignore::default(),
        }
    }
}

/// One settable scalar.
pub struct Setting {
    pub key: &'static str,
    pub default: &'static str,
    pub help: &'static str,
    pub validate: fn(&str) -> Result<String>,
}

fn any(v: &str) -> Result<String> {
    Ok(v.to_string())
}
fn link_mode(v: &str) -> Result<String> {
    match v {
        "symlink" | "copy" => Ok(v.into()),
        _ => bail!("link must be `symlink` or `copy`"),
    }
}
fn boolean(v: &str) -> Result<String> {
    match v {
        "true" | "yes" | "on" => Ok("true".into()),
        "false" | "no" | "off" => Ok("false".into()),
        _ => bail!("expected true or false"),
    }
}
fn duration(v: &str) -> Result<String> {
    parse_duration(v)?;
    Ok(v.to_string())
}

pub const SETTINGS: &[Setting] = &[
    Setting {
        key: "default_registry",
        default: "",
        help: "local name of the registry new items go to",
        validate: any,
    },
    Setting {
        key: "agents",
        default: "auto",
        help: "`auto` (every detected agent tool) or a comma list of agent ids",
        validate: any,
    },
    Setting {
        key: "link",
        default: "symlink",
        help: "machine scope: `symlink` or `copy`",
        validate: link_mode,
    },
    Setting {
        key: "fetch_interval",
        default: "10m",
        help: "how stale a registry clone may be before a read fetches (`0` always fetches)",
        validate: duration,
    },
    Setting {
        key: "update_auto",
        default: "false",
        help: "upgrade ctmgr without asking when it is too old for a registry",
        validate: boolean,
    },
];

pub fn keys() -> Vec<&'static str> {
    SETTINGS.iter().map(|s| s.key).collect()
}

fn setting(key: &str) -> Result<&'static Setting> {
    SETTINGS
        .iter()
        .find(|s| s.key == key)
        .with_context(|| format!("unknown setting `{key}` (settable: {})", keys().join(", ")))
}

/// `10m`, `2h`, `30s`, `0`.
pub fn parse_duration(s: &str) -> Result<Duration> {
    let s = s.trim();
    if s == "0" {
        return Ok(Duration::ZERO);
    }
    let (num, unit) = s.split_at(s.find(|c: char| !c.is_ascii_digit()).unwrap_or(s.len()));
    let n: u64 = num
        .parse()
        .with_context(|| format!("`{s}` is not a duration (e.g. 10m, 2h, 30s)"))?;
    let secs = match unit {
        "s" => n,
        "m" | "" => n * 60,
        "h" => n * 3600,
        "d" => n * 86400,
        _ => bail!("`{s}` is not a duration (e.g. 10m, 2h, 30s)"),
    };
    Ok(Duration::from_secs(secs))
}

fn path() -> Result<PathBuf> {
    paths::config_file()
}

/// Load the config; a missing file is the defaults.
pub fn load() -> Result<Config> {
    let p = path()?;
    match fs::read_to_string(&p) {
        Ok(t) => toml::from_str(&t).with_context(|| format!("parsing {}", p.display())),
        Err(_) => Ok(Config::default()),
    }
}

fn load_doc() -> Result<DocumentMut> {
    let p = path()?;
    match fs::read_to_string(&p) {
        Ok(t) => t.parse().with_context(|| {
            format!(
                "{} cannot be parsed; fix it by hand before changing settings",
                p.display()
            )
        }),
        Err(_) => Ok(DocumentMut::new()),
    }
}

fn save_doc(doc: &DocumentMut) -> Result<()> {
    let p = path()?;
    fs::create_dir_all(p.parent().context("config path has no parent")?)?;
    fs::write(&p, doc.to_string())?;
    Ok(())
}

/// The effective value of a scalar setting, as text.
pub fn get(cfg: &Config, key: &str) -> Result<String> {
    setting(key)?;
    Ok(match key {
        "default_registry" => cfg.default_registry.clone().unwrap_or_default(),
        "agents" => cfg.agents.clone(),
        "link" => cfg.link.clone(),
        "fetch_interval" => cfg.fetch_interval.clone(),
        "update_auto" => cfg.update_auto.to_string(),
        _ => unreachable!("every SETTINGS key is handled"),
    })
}

/// Set (or with `None`, unset) a scalar setting.
pub fn set(key: &str, value: Option<&str>) -> Result<Option<String>> {
    let s = setting(key)?;
    let mut doc = load_doc()?;
    match value {
        Some(v) => {
            let v = (s.validate)(v)?;
            if key == "default_registry" {
                let cfg = load()?;
                if !cfg.registries.iter().any(|r| r.name == v) {
                    bail!("no registry named `{v}` (see `ctmgr registry list`)");
                }
            }
            doc[key] = if key == "update_auto" {
                toml_edit::value(v == "true")
            } else {
                toml_edit::value(v.clone())
            };
            save_doc(&doc)?;
            Ok(Some(v))
        }
        None => {
            doc.remove(key);
            save_doc(&doc)?;
            Ok(None)
        }
    }
}

/// Add a registry entry.
pub fn add_registry(r: &RegistryConfig) -> Result<()> {
    let mut doc = load_doc()?;
    if !doc.contains_key("registry") {
        doc["registry"] = Item::ArrayOfTables(ArrayOfTables::new());
    }
    let arr = doc["registry"]
        .as_array_of_tables_mut()
        .context("`registry` must be [[registry]] tables")?;
    if arr
        .iter()
        .any(|t| t.get("name").and_then(|v| v.as_str()) == Some(r.name.as_str()))
    {
        bail!("a registry named `{}` already exists", r.name);
    }
    let mut t = Table::new();
    t["name"] = toml_edit::value(r.name.clone());
    t["url"] = toml_edit::value(r.url.clone());
    if let Some(ns) = &r.namespace {
        t["namespace"] = toml_edit::value(ns.clone());
    }
    if let Some(id) = &r.id {
        t["id"] = toml_edit::value(id.clone());
    }
    arr.push(t);
    save_doc(&doc)
}

/// Update fields of a registry entry (`id`, `namespace`, `url`).
pub fn update_registry(name: &str, field: &str, value: &str) -> Result<()> {
    let mut doc = load_doc()?;
    let arr = doc
        .get_mut("registry")
        .and_then(|i| i.as_array_of_tables_mut())
        .with_context(|| format!("no registry named `{name}`"))?;
    let t = arr
        .iter_mut()
        .find(|t| t.get("name").and_then(|v| v.as_str()) == Some(name))
        .with_context(|| format!("no registry named `{name}`"))?;
    t[field] = toml_edit::value(value);
    save_doc(&doc)
}

pub fn remove_registry(name: &str) -> Result<()> {
    let mut doc = load_doc()?;
    let arr = doc
        .get_mut("registry")
        .and_then(|i| i.as_array_of_tables_mut())
        .with_context(|| format!("no registry named `{name}`"))?;
    let before = arr.len();
    arr.retain(|t| t.get("name").and_then(|v| v.as_str()) != Some(name));
    if arr.len() == before {
        bail!("no registry named `{name}`");
    }
    if doc.get("default_registry").and_then(|v| v.as_str()) == Some(name) {
        doc.remove("default_registry");
    }
    save_doc(&doc)
}

/// Add a name to `[ignore]`.
pub fn ignore(kind: &str, name: &str) -> Result<()> {
    let mut doc = load_doc()?;
    if !doc.contains_key("ignore") {
        doc["ignore"] = Item::Table(Table::new());
    }
    let t = doc["ignore"]
        .as_table_mut()
        .context("`ignore` must be a table")?;
    if !t.contains_key(kind) {
        t[kind] = toml_edit::value(toml_edit::Array::new());
    }
    let arr = t[kind]
        .as_array_mut()
        .context("ignore lists must be arrays")?;
    if !arr.iter().any(|v| v.as_str() == Some(name)) {
        arr.push(name);
    }
    save_doc(&doc)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn durations_parse() {
        assert_eq!(parse_duration("10m").unwrap(), Duration::from_secs(600));
        assert_eq!(parse_duration("0").unwrap(), Duration::ZERO);
        assert!(parse_duration("ten").is_err());
    }
}
