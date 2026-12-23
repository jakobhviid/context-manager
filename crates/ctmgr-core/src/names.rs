//! Names, references, versions and selectors (SPEC section 1).

use std::fmt;

use anyhow::{bail, Context, Result};
use semver::Version;

/// Validate a namespace or item name.
pub fn validate(kind: &str, s: &str) -> Result<()> {
    let ok = !s.is_empty()
        && s.len() <= 64
        && s.bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        && !s.starts_with('-')
        && !s.ends_with('-')
        && !s.contains("--");
    if !ok {
        bail!(
            "invalid {kind} `{s}`: use lowercase letters, digits and single `-`, \
             1 to 64 characters, not starting or ending with `-`"
        );
    }
    Ok(())
}

/// Parse a version, accepting a leading `v`.
pub fn parse_version(s: &str) -> Result<Version> {
    let t = s.trim().trim_start_matches('v');
    Version::parse(t).with_context(|| format!("`{s}` is not a version (want MAJOR.MINOR.PATCH)"))
}

/// A version selector: none (latest), `5`, `5.1` or `5.1.2`.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Selector {
    pub major: Option<u64>,
    pub minor: Option<u64>,
    pub patch: Option<u64>,
}

impl Selector {
    pub fn parse(s: &str) -> Result<Selector> {
        let t = s.trim().trim_start_matches('v');
        if t.is_empty() {
            return Ok(Selector::default());
        }
        let parts: Vec<&str> = t.split('.').collect();
        if parts.len() > 3 {
            bail!("`{s}` is not a version selector (want 5, 5.1 or 5.1.2)");
        }
        let num = |p: &str| -> Result<u64> {
            p.parse()
                .with_context(|| format!("`{s}` is not a version selector (want 5, 5.1 or 5.1.2)"))
        };
        Ok(Selector {
            major: parts.first().map(|p| num(p)).transpose()?,
            minor: parts.get(1).map(|p| num(p)).transpose()?,
            patch: parts.get(2).map(|p| num(p)).transpose()?,
        })
    }

    pub fn is_latest(&self) -> bool {
        self.major.is_none()
    }

    pub fn is_exact(&self) -> bool {
        self.patch.is_some()
    }

    pub fn matches(&self, v: &Version) -> bool {
        self.major.is_none_or(|m| v.major == m)
            && self.minor.is_none_or(|m| v.minor == m)
            && self.patch.is_none_or(|m| v.patch == m)
            && v.pre.is_empty()
    }

    /// The highest version in `versions` this selector accepts.
    pub fn pick<'a>(&self, versions: &'a [Version]) -> Option<&'a Version> {
        versions.iter().filter(|v| self.matches(v)).max()
    }
}

impl fmt::Display for Selector {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let parts: Vec<String> = [self.major, self.minor, self.patch]
            .iter()
            .map_while(|p| p.map(|n| n.to_string()))
            .collect();
        write!(f, "{}", parts.join("."))
    }
}

/// What a user typed to name an item: `[registry:][namespace/]name[@selector]`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reference {
    pub registry: Option<String>,
    pub namespace: Option<String>,
    pub name: String,
    pub selector: Selector,
    /// Whether an `@...` part was given at all.
    pub has_selector: bool,
}

impl Reference {
    pub fn parse(s: &str) -> Result<Reference> {
        if s.starts_with('.') || s.starts_with('/') || s.starts_with('~') || s.contains("/./") {
            bail!(
                "`{s}` looks like a path; this command takes an item name such as \
                 `team/pr-review` (`ctmgr upload <path>` publishes a folder, \
                 `ctmgr adopt <path>` publishes and tracks it)"
            );
        }
        let (body, sel) = match s.rsplit_once('@') {
            Some((b, v)) => (b, Some(v)),
            None => (s, None),
        };
        let (registry, rest) = match body.split_once(':') {
            Some((r, rest)) => (Some(r.to_string()), rest),
            None => (None, body),
        };
        let (namespace, name) = match rest.split_once('/') {
            Some((n, m)) => (Some(n.to_string()), m.to_string()),
            None => (None, rest.to_string()),
        };
        if let Some(ns) = &namespace {
            validate("namespace", ns)?;
        }
        validate("name", &name)?;
        Ok(Reference {
            registry,
            namespace,
            name,
            selector: sel.map(Selector::parse).transpose()?.unwrap_or_default(),
            has_selector: sel.is_some(),
        })
    }
}

/// A full name, `namespace/name`.
pub fn full(namespace: &str, name: &str) -> String {
    format!("{namespace}/{name}")
}

/// Split a full name.
pub fn split_full(full: &str) -> Result<(String, String)> {
    match full.split_once('/') {
        Some((n, m)) => Ok((n.to_string(), m.to_string())),
        None => bail!("`{full}` is not a full name (want namespace/name)"),
    }
}

/// The tag of a published version.
pub fn tag(full: &str, v: &Version) -> String {
    format!("{full}@{v}")
}

/// Parse a tag back into (full name, version).
pub fn parse_tag(tag: &str) -> Option<(String, Version)> {
    let (full, v) = tag.rsplit_once('@')?;
    full.split_once('/')?;
    Some((full.to_string(), Version::parse(v).ok()?))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(s: &str) -> Version {
        Version::parse(s).unwrap()
    }

    #[test]
    fn selectors_pick_the_highest_match() {
        let vs = vec![v("1.0.0"), v("1.2.0"), v("2.0.0"), v("2.1.3")];
        assert_eq!(Selector::parse("").unwrap().pick(&vs), Some(&v("2.1.3")));
        assert_eq!(Selector::parse("1").unwrap().pick(&vs), Some(&v("1.2.0")));
        assert_eq!(
            Selector::parse("v2.0").unwrap().pick(&vs),
            Some(&v("2.0.0"))
        );
        assert_eq!(Selector::parse("3").unwrap().pick(&vs), None);
    }

    #[test]
    fn references_parse_every_form() {
        let r = Reference::parse("mine:energy/dso@5").unwrap();
        assert_eq!(r.registry.as_deref(), Some("mine"));
        assert_eq!(r.namespace.as_deref(), Some("energy"));
        assert_eq!(r.name, "dso");
        assert_eq!(r.selector.to_string(), "5");
        let r = Reference::parse("dso").unwrap();
        assert!(r.registry.is_none() && r.namespace.is_none() && !r.has_selector);
        assert!(Reference::parse("Bad_Name").is_err());
    }

    #[test]
    fn tags_round_trip() {
        let t = tag("energy/dso", &v("1.2.0"));
        assert_eq!(t, "energy/dso@1.2.0");
        assert_eq!(parse_tag(&t), Some(("energy/dso".into(), v("1.2.0"))));
    }
}
