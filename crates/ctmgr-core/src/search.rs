//! `search`, `suggest` and `compare`: plain text ranking over the registries. No
//! model is called; the agent asking is the model.

use serde::Serialize;

use crate::item::{self, Kind, Meta};
use crate::registry::Registries;
use anyhow::Result;

#[derive(Debug, Clone, Serialize)]
pub struct Hit {
    pub registry: String,
    pub name: String,
    pub kind: Kind,
    pub category: String,
    pub description: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub use_when: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub not_for: Option<String>,
    pub latest: Option<String>,
    pub score: f64,
    pub matched: Vec<String>,
}

const STOP: &[&str] = &[
    "a",
    "an",
    "and",
    "are",
    "as",
    "at",
    "be",
    "for",
    "from",
    "how",
    "i",
    "in",
    "is",
    "it",
    "me",
    "my",
    "of",
    "on",
    "or",
    "please",
    "should",
    "some",
    "something",
    "that",
    "the",
    "this",
    "to",
    "use",
    "want",
    "we",
    "what",
    "with",
    "you",
    "there",
    "any",
    "can",
    "do",
    "does",
    "need",
];

pub fn tokens(s: &str) -> Vec<String> {
    s.to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|t| t.len() > 1 && !STOP.contains(t))
        .map(|t| t.to_string())
        .collect()
}

/// One searchable document per item.
struct Doc {
    hit: Hit,
    fields: Vec<(f64, Vec<String>)>,
}

fn headings(body: &str) -> String {
    body.lines()
        .filter(|l| l.starts_with('#'))
        .collect::<Vec<_>>()
        .join(" ")
}

fn docs(regs: &mut Registries, kind: Option<Kind>, category: Option<&str>) -> Result<Vec<Doc>> {
    let mut out = Vec::new();
    for reg in regs.all()?.iter() {
        for it in reg.items()? {
            if kind.is_some_and(|k| k != it.kind) {
                continue;
            }
            let Ok(meta) = item::read_meta(it.kind, &it.dir) else {
                continue;
            };
            if category.is_some_and(|c| c != meta.category()) {
                continue;
            }
            let body = item::read_body(it.kind, &it.dir).unwrap_or_default();
            let fields = vec![
                (4.0, tokens(&format!("{} {}", it.name, it.namespace))),
                (2.0, tokens(&meta.description)),
                (2.0, tokens(meta.use_when.as_deref().unwrap_or(""))),
                (1.0, tokens(&headings(&body))),
                (0.3, tokens(&body)),
            ];
            out.push(Doc {
                hit: hit(
                    &reg.name,
                    &it.full(),
                    it.kind,
                    &meta,
                    reg.latest(&it.full()).map(|v| v.to_string()),
                ),
                fields,
            });
        }
    }
    Ok(out)
}

fn hit(registry: &str, name: &str, kind: Kind, meta: &Meta, latest: Option<String>) -> Hit {
    Hit {
        registry: registry.to_string(),
        name: name.to_string(),
        kind,
        category: meta.category().to_string(),
        description: meta.description.clone(),
        use_when: meta.use_when.clone(),
        not_for: meta.not_for.clone(),
        latest,
        score: 0.0,
        matched: Vec::new(),
    }
}

/// Rank items against a query. An empty query lists everything.
pub fn rank(
    regs: &mut Registries,
    query: &str,
    kind: Option<Kind>,
    category: Option<&str>,
) -> Result<Vec<Hit>> {
    let q = tokens(query);
    let docs = docs(regs, kind, category)?;
    if q.is_empty() {
        return Ok(docs.into_iter().map(|d| d.hit).collect());
    }
    let n = docs.len().max(1) as f64;
    let dfs: Vec<f64> = q
        .iter()
        .map(|t| {
            docs.iter()
                .filter(|d| d.fields.iter().any(|(_, f)| f.iter().any(|x| x == t)))
                .count() as f64
        })
        .collect();
    let mut out = Vec::new();
    for mut d in docs {
        let mut score = 0.0;
        let mut matched = Vec::new();
        for (t, df) in q.iter().zip(&dfs) {
            let idf = ((n + 1.0) / (df + 0.5)).ln().max(0.1);
            let mut tf = 0.0;
            for (w, f) in &d.fields {
                let c = f
                    .iter()
                    .filter(|x| *x == t || (t.len() > 4 && x.starts_with(t.as_str())))
                    .count() as f64;
                tf += w * c.min(3.0);
            }
            if tf > 0.0 {
                score += idf * tf;
                matched.push(t.clone());
            }
        }
        if score > 0.0 {
            d.hit.score = (score * 100.0).round() / 100.0;
            d.hit.matched = matched;
            out.push(d.hit);
        }
    }
    out.sort_by(|a, b| {
        b.score
            .partial_cmp(&a.score)
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    Ok(out)
}

/// Word overlap of two descriptions, 0 to 1 (Jaccard). Used by `check`.
pub fn similarity(a: &str, b: &str) -> f64 {
    let ta: std::collections::BTreeSet<String> = tokens(a).into_iter().collect();
    let tb: std::collections::BTreeSet<String> = tokens(b).into_iter().collect();
    if ta.is_empty() || tb.is_empty() {
        return 0.0;
    }
    ta.intersection(&tb).count() as f64 / ta.union(&tb).count() as f64
}
