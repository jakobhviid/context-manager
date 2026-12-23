//! Names, references, versions and selectors (SPEC section 1).

use std::fmt;

use anyhow::{bail, Context, Result};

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

/// An item version: a counter, `1`, `2`, `3`. Every upload is the next whole
/// number. Versions published before counters (`1.1.0`) are still read and
/// sort in place; they print in full, counters print as one number.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub struct Version {
    pub major: u64,
    pub minor: u64,
    pub patch: u64,
}

impl Version {
    pub const fn new(major: u64, minor: u64, patch: u64) -> Version {
        Version {
            major,
            minor,
            patch,
        }
    }

    /// The version a new upload gets after `self`.
    pub fn next(&self) -> Version {
        Version::new(self.major + 1, 0, 0)
    }

    /// Parse `3`, `v3`, or an older `1.1.0` / `1.1`.
    pub fn parse(s: &str) -> Result<Version> {
        let t = s.trim().trim_start_matches('v');
        let bad = || format!("`{s}` is not a version (want a number such as 3)");
        let parts: Vec<&str> = t.split('.').collect();
        if t.is_empty() || parts.len() > 3 {
            bail!(bad());
        }
        let num = |i: usize| -> Result<u64> {
            match parts.get(i) {
                Some(p) => p.parse().with_context(bad),
                None => Ok(0),
            }
        };
        Ok(Version::new(num(0)?, num(1)?, num(2)?))
    }
}

impl fmt::Display for Version {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.minor == 0 && self.patch == 0 {
            write!(f, "{}", self.major)
        } else {
            write!(f, "{}.{}.{}", self.major, self.minor, self.patch)
        }
    }
}

/// Parse a version, accepting a leading `v`.
pub fn parse_version(s: &str) -> Result<Version> {
    Version::parse(s)
}

/// A version string in its canonical form (`1.0.0` becomes `1`); other text is
/// returned as it is.
pub fn canonical(s: &str) -> String {
    Version::parse(s).map_or_else(|_| s.to_string(), |v| v.to_string())
}

/// A version selector: none (the latest), or one exact version (a pin).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Selector(pub Option<Version>);

impl Selector {
    pub fn parse(s: &str) -> Result<Selector> {
        let t = s.trim();
        if t.is_empty() {
            return Ok(Selector(None));
        }
        Ok(Selector(Some(Version::parse(t)?)))
    }

    pub fn is_latest(&self) -> bool {
        self.0.is_none()
    }

    pub fn is_exact(&self) -> bool {
        self.0.is_some()
    }

    pub fn matches(&self, v: &Version) -> bool {
        self.0.as_ref().is_none_or(|x| x == v)
    }

    /// The highest version in `versions` this selector accepts.
    pub fn pick<'a>(&self, versions: &'a [Version]) -> Option<&'a Version> {
        versions.iter().filter(|v| self.matches(v)).max()
    }
}

impl fmt::Display for Selector {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.0 {
            Some(v) => write!(f, "{v}"),
            None => Ok(()),
        }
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
    fn versions_are_counters_and_read_old_ones() {
        assert_eq!(v("3").to_string(), "3");
        assert_eq!(v("v3").to_string(), "3");
        assert_eq!(v("1.0.0").to_string(), "1");
        assert_eq!(v("1.1.0").to_string(), "1.1.0");
        assert!(v("1.1.0") < v("2") && v("1") < v("1.1.0"));
        assert_eq!(v("1.1.0").next(), v("2"));
        assert!(Version::parse("x").is_err());
        assert_eq!(canonical("1.0.0"), "1");
    }

    #[test]
    fn selectors_are_latest_or_exact() {
        let vs = vec![v("1"), v("1.1.0"), v("2"), v("3")];
        assert_eq!(Selector::parse("").unwrap().pick(&vs), Some(&v("3")));
        assert_eq!(Selector::parse("2").unwrap().pick(&vs), Some(&v("2")));
        assert_eq!(
            Selector::parse("1.1.0").unwrap().pick(&vs),
            Some(&v("1.1.0"))
        );
        assert_eq!(Selector::parse("4").unwrap().pick(&vs), None);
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
        let t = tag("energy/dso", &v("2"));
        assert_eq!(t, "energy/dso@2");
        assert_eq!(parse_tag(&t), Some(("energy/dso".into(), v("2"))));
        assert_eq!(
            parse_tag("energy/dso@1.2.0"),
            Some(("energy/dso".into(), v("1.2.0")))
        );
    }
}
