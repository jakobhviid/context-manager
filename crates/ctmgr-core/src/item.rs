//! Kinds and manifests (SPEC section 3). One row per kind; adding a kind means
//! adding a variant and its row in each `match`, not new commands.

use std::fmt;
use std::fs;
use std::path::Path;

use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use serde_yaml::{Mapping, Value};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, PartialOrd, Ord)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Skill,
    Persona,
    Space,
}

impl Kind {
    pub const ALL: [Kind; 3] = [Kind::Skill, Kind::Persona, Kind::Space];

    /// The registry folder holding items of this kind.
    pub fn dir(self) -> &'static str {
        match self {
            Kind::Skill => "skills",
            Kind::Persona => "personas",
            Kind::Space => "spaces",
        }
    }

    /// The manifest file that states the kind inside an item folder.
    pub fn manifest(self) -> &'static str {
        match self {
            Kind::Skill => "SKILL.md",
            Kind::Persona => "PERSONA.md",
            Kind::Space => "SPACE.toml",
        }
    }

    pub fn parse(s: &str) -> Result<Kind> {
        match s.trim().trim_end_matches('s') {
            "skill" => Ok(Kind::Skill),
            "persona" => Ok(Kind::Persona),
            "space" => Ok(Kind::Space),
            _ => bail!("unknown kind `{s}` (skill, persona or space)"),
        }
    }

    /// Which kind a folder holds, judged by its manifest file.
    pub fn of_dir(dir: &Path) -> Option<Kind> {
        Kind::ALL
            .into_iter()
            .find(|k| dir.join(k.manifest()).is_file())
    }

    /// Whether items of this kind are installed (spaces are used to create projects).
    pub fn installable(self) -> bool {
        self != Kind::Space
    }
}

impl fmt::Display for Kind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Kind::Skill => "skill",
            Kind::Persona => "persona",
            Kind::Space => "space",
        })
    }
}

/// The fields ctmgr reads from any manifest.
#[derive(Debug, Clone, Default, Serialize)]
pub struct Meta {
    pub name: String,
    pub description: String,
    pub version: Option<String>,
    pub category: Option<String>,
    pub use_when: Option<String>,
    pub not_for: Option<String>,
    pub language: Option<String>,
    pub derived_from: Option<String>,
    /// Items this one needs installed beside it (`metadata.requires`, or
    /// `requires` in `SPACE.toml`), as written: `ns/name` or `ns/name@3`.
    pub requires: Vec<String>,
}

impl Meta {
    pub fn category(&self) -> &str {
        self.category.as_deref().unwrap_or("general")
    }
}

/// A space template's `SPACE.toml`.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SpaceManifest {
    pub name: String,
    pub description: String,
    #[serde(default)]
    pub version: Option<String>,
    #[serde(default)]
    pub category: Option<String>,
    #[serde(default)]
    pub extends: Option<String>,
    #[serde(default)]
    pub requires: Vec<String>,
    #[serde(default)]
    pub managed: Vec<String>,
    #[serde(default)]
    pub variables: Vec<Variable>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Variable {
    pub name: String,
    #[serde(default)]
    pub prompt: Option<String>,
    #[serde(default)]
    pub list: bool,
    #[serde(default)]
    pub default: Option<String>,
}

/// Split Markdown into (frontmatter YAML, body). Errors when there is none.
pub fn split_frontmatter(text: &str) -> Result<(&str, &str)> {
    let rest = text
        .strip_prefix("---\n")
        .or_else(|| text.strip_prefix("---\r\n"))
        .context("no YAML frontmatter (the file must start with `---`)")?;
    let end = rest
        .find("\n---\n")
        .map(|i| (i, i + 5))
        .or_else(|| rest.find("\n---\r\n").map(|i| (i, i + 6)))
        .or_else(|| rest.strip_suffix("\n---").map(|r| (r.len(), rest.len())))
        .context("frontmatter is not closed with `---`")?;
    Ok((&rest[..end.0], &rest[end.1..]))
}

fn str_field(map: &Mapping, key: &str) -> Option<String> {
    match map.get(Value::String(key.into()))? {
        Value::String(s) => Some(s.clone()),
        Value::Number(n) => Some(n.to_string()),
        Value::Bool(b) => Some(b.to_string()),
        _ => None,
    }
}

/// `metadata.requires`: one string of references separated by commas or
/// whitespace (the Agent Skills spec keeps metadata values strings), or a YAML
/// list of them.
fn requires_field(map: &Mapping) -> Vec<String> {
    let split = |s: &str| -> Vec<String> {
        s.split(|c: char| c == ',' || c.is_whitespace())
            .filter(|p| !p.is_empty())
            .map(String::from)
            .collect()
    };
    match map.get(Value::String("requires".into())) {
        Some(Value::String(s)) => split(s),
        Some(Value::Sequence(items)) => items
            .iter()
            .filter_map(|v| v.as_str())
            .flat_map(split)
            .collect(),
        _ => Vec::new(),
    }
}

/// Read the manifest of the item in `dir`.
pub fn read_meta(kind: Kind, dir: &Path) -> Result<Meta> {
    let path = dir.join(kind.manifest());
    let text = fs::read_to_string(&path).with_context(|| format!("reading {}", path.display()))?;
    parse_meta(kind, &text).with_context(|| path.display().to_string())
}

/// Parse the text of a manifest.
pub fn parse_meta(kind: Kind, text: &str) -> Result<Meta> {
    match kind {
        Kind::Space => {
            let m: SpaceManifest = toml::from_str(text).context("parsing SPACE.toml")?;
            Ok(Meta {
                name: m.name,
                description: m.description,
                version: m.version,
                category: m.category,
                requires: m.requires,
                ..Meta::default()
            })
        }
        Kind::Skill | Kind::Persona => {
            let (fm, _) = split_frontmatter(text)?;
            let map: Mapping = serde_yaml::from_str(fm).context("parsing the frontmatter")?;
            let md = match map.get(Value::String("metadata".into())) {
                Some(Value::Mapping(m)) => m.clone(),
                _ => Mapping::new(),
            };
            Ok(Meta {
                name: str_field(&map, "name").unwrap_or_default(),
                description: str_field(&map, "description").unwrap_or_default(),
                version: str_field(&md, "version"),
                category: str_field(&md, "category"),
                use_when: str_field(&md, "use_when"),
                not_for: str_field(&md, "not_for"),
                language: str_field(&md, "language"),
                derived_from: str_field(&md, "derived_from"),
                requires: requires_field(&md),
            })
        }
    }
}

pub fn read_space(dir: &Path) -> Result<SpaceManifest> {
    let path = dir.join(Kind::Space.manifest());
    let text = fs::read_to_string(&path).with_context(|| format!("reading {}", path.display()))?;
    toml::from_str(&text).with_context(|| format!("parsing {}", path.display()))
}

/// The Markdown body of a skill or persona (everything after the frontmatter).
pub fn read_body(kind: Kind, dir: &Path) -> Result<String> {
    let text = fs::read_to_string(dir.join(kind.manifest()))?;
    match kind {
        Kind::Space => Ok(String::new()),
        _ => Ok(split_frontmatter(&text)?.1.to_string()),
    }
}

/// Set metadata fields (e.g. `version`, `derived_from`) in the manifest in `dir`,
/// keeping the body byte for byte.
pub fn set_metadata(kind: Kind, dir: &Path, fields: &[(&str, &str)]) -> Result<()> {
    let path = dir.join(kind.manifest());
    let text = fs::read_to_string(&path)?;
    let out = match kind {
        Kind::Space => {
            let mut doc: toml_edit::DocumentMut = text.parse().context("parsing SPACE.toml")?;
            for (k, v) in fields {
                if *k == "derived_from" {
                    continue; // spaces record provenance through `extends`
                }
                doc[*k] = toml_edit::value(*v);
            }
            doc.to_string()
        }
        Kind::Skill | Kind::Persona => {
            let (fm, body) = split_frontmatter(&text)?;
            let mut map: Mapping = serde_yaml::from_str(fm)?;
            let key = Value::String("metadata".into());
            let mut md = match map.get(&key) {
                Some(Value::Mapping(m)) => m.clone(),
                _ => Mapping::new(),
            };
            for (k, v) in fields {
                md.insert(Value::String((*k).into()), Value::String((*v).into()));
            }
            map.insert(key, Value::Mapping(md));
            let yaml = serde_yaml::to_string(&map)?;
            format!("---\n{yaml}---\n{body}")
        }
    };
    fs::write(&path, out)?;
    Ok(())
}

/// Rewrite what an item requires (for `copy --with-requires`): `requires` in
/// `SPACE.toml`, else `metadata.requires` as one comma-separated string.
pub fn set_requires(kind: Kind, dir: &Path, requires: &[String]) -> Result<()> {
    match kind {
        Kind::Space => {
            let path = dir.join(kind.manifest());
            let mut doc: toml_edit::DocumentMut = fs::read_to_string(&path)?
                .parse()
                .context("parsing SPACE.toml")?;
            let mut arr = toml_edit::Array::new();
            for r in requires {
                arr.push(r.as_str());
            }
            doc["requires"] = toml_edit::value(arr);
            fs::write(&path, doc.to_string())?;
            Ok(())
        }
        _ => set_metadata(kind, dir, &[("requires", &requires.join(", "))]),
    }
}

/// Rewrite the `name` field of a skill or persona (for `--as` and `fork`).
pub fn set_metadata_name(kind: Kind, dir: &Path, name: &str) -> Result<()> {
    let path = dir.join(kind.manifest());
    let text = fs::read_to_string(&path)?;
    let (fm, body) = split_frontmatter(&text)?;
    let mut map: Mapping = serde_yaml::from_str(fm)?;
    map.insert(Value::String("name".into()), Value::String(name.into()));
    fs::write(
        &path,
        format!("---\n{}---\n{body}", serde_yaml::to_string(&map)?),
    )?;
    Ok(())
}

/// The descriptions `ctmgr new` writes, which must be replaced before publishing.
pub const SCAFFOLD_DESCRIPTIONS: [&str; 3] = [
    "What this skill does and when to use it. Name the triggers.",
    "Who this is, and the point of view they review from.",
    "What spaces made from this template are for",
];

/// Validate an item folder against SPEC section 3. Returns the meta on success.
pub fn validate(kind: Kind, dir: &Path) -> Result<Meta> {
    let folder = dir
        .file_name()
        .map(|f| f.to_string_lossy().into_owned())
        .unwrap_or_default();
    validate_as(kind, dir, &folder)
}

/// Validate an item whose folder is not named after it (a versioned store
/// folder, say); `folder` is the name it must have.
pub fn validate_as(kind: Kind, dir: &Path, folder: &str) -> Result<Meta> {
    let meta = read_meta(kind, dir)?;
    if meta.name.is_empty() {
        bail!("{}: `name` is missing", kind.manifest());
    }
    crate::names::validate("name", &meta.name)?;
    if meta.name != folder {
        bail!(
            "{}: `name` is `{}` but the folder is `{folder}`; they must match",
            kind.manifest(),
            meta.name
        );
    }
    if meta.description.trim().is_empty() {
        bail!("{}: `description` is missing", kind.manifest());
    }
    if meta.description.len() > 1024 {
        bail!(
            "{}: `description` is longer than 1024 characters",
            kind.manifest()
        );
    }
    if kind == Kind::Space {
        read_space(dir)?;
    }
    Ok(meta)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn metadata_round_trips_and_keeps_the_body() {
        let d = tempfile::tempdir().unwrap();
        let dir = d.path().join("dso");
        fs::create_dir(&dir).unwrap();
        fs::write(
            dir.join("PERSONA.md"),
            "---\nname: dso\ndescription: Grid operator\n---\n\n# DSO\n\nBody.\n",
        )
        .unwrap();
        set_metadata(Kind::Persona, &dir, &[("version", "3")]).unwrap();
        let m = validate(Kind::Persona, &dir).unwrap();
        assert_eq!(m.version.as_deref(), Some("3"));
        assert_eq!(
            read_body(Kind::Persona, &dir).unwrap(),
            "\n# DSO\n\nBody.\n"
        );
    }

    #[test]
    fn requires_reads_a_string_or_a_list() {
        let m = parse_meta(
            Kind::Skill,
            "---\nname: a\ndescription: b\nmetadata:\n  requires: \"acme/x, acme/y@2  acme/z\"\n---\n",
        )
        .unwrap();
        assert_eq!(m.requires, ["acme/x", "acme/y@2", "acme/z"]);
        let m = parse_meta(
            Kind::Skill,
            "---\nname: a\ndescription: b\nmetadata:\n  requires:\n    - acme/x\n    - acme/y@2\n---\n",
        )
        .unwrap();
        assert_eq!(m.requires, ["acme/x", "acme/y@2"]);
    }

    #[test]
    fn name_must_match_folder() {
        let d = tempfile::tempdir().unwrap();
        let dir = d.path().join("other");
        fs::create_dir(&dir).unwrap();
        fs::write(dir.join("SKILL.md"), "---\nname: x\ndescription: y\n---\n").unwrap();
        assert!(validate(Kind::Skill, &dir).is_err());
    }
}
