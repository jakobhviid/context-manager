//! The agent table (SPEC section 7): which agent tools exist, how to detect them,
//! where they read skills, and where rendered persona subagents go.
//!
//! The skill folders and detection markers are converted from vercel-labs/skills
//! (`src/agents/definitions.ts`), MIT License, Copyright (c) Vercel, Inc. Agents
//! with custom detection there are reduced to their marker folder here.

use std::path::{Path, PathBuf};

use anyhow::Result;

use crate::paths;

/// How a tool wants persona subagents written.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SubagentFormat {
    /// `<name>.md` with `name` and `description` frontmatter (Claude Code).
    ClaudeMd,
    /// `<name>.md` with `description` and `mode: subagent` (OpenCode).
    OpencodeMd,
    /// `<name>.toml` with `name`, `description`, `developer_instructions` (Codex).
    CodexToml,
    /// `<name>.agent.md` with `name` and `description` (GitHub Copilot).
    CopilotMd,
}

impl SubagentFormat {
    pub fn file_name(self, name: &str) -> String {
        match self {
            SubagentFormat::ClaudeMd | SubagentFormat::OpencodeMd => format!("{name}.md"),
            SubagentFormat::CodexToml => format!("{name}.toml"),
            SubagentFormat::CopilotMd => format!("{name}.agent.md"),
        }
    }
}

/// Where a path is rooted.
#[derive(Debug, Clone, Copy)]
pub enum Root {
    Home,
    ConfigHome,
}

pub struct Agent {
    pub id: &'static str,
    pub name: &'static str,
    /// Marker under its root that says the tool is installed.
    pub detect: (Root, &'static str),
    /// Project-relative skill folder.
    pub project_skills: &'static str,
    /// User skill folder under its root.
    pub user_skills: (Root, &'static str),
    /// Persona subagents: (project folder, user folder, format).
    pub subagents: Option<(&'static str, (Root, &'static str), SubagentFormat)>,
}

const H: Root = Root::Home;
const C: Root = Root::ConfigHome;

const fn shared(id: &'static str, name: &'static str, detect: (Root, &'static str)) -> Agent {
    Agent {
        id,
        name,
        detect,
        project_skills: ".agents/skills",
        user_skills: (H, ".agents/skills"),
        subagents: None,
    }
}

const fn own(
    id: &'static str,
    name: &'static str,
    dir: &'static str,
    marker: &'static str,
) -> Agent {
    Agent {
        id,
        name,
        detect: (H, marker),
        project_skills: dir,
        user_skills: (H, dir),
        subagents: None,
    }
}

pub const AGENTS: &[Agent] = &[
    Agent {
        id: "claude-code",
        name: "Claude Code",
        detect: (H, ".claude"),
        project_skills: ".claude/skills",
        user_skills: (H, ".claude/skills"),
        subagents: Some((
            ".claude/agents",
            (H, ".claude/agents"),
            SubagentFormat::ClaudeMd,
        )),
    },
    Agent {
        id: "codex",
        name: "Codex",
        detect: (H, ".codex"),
        project_skills: ".agents/skills",
        user_skills: (H, ".agents/skills"),
        subagents: Some((
            ".codex/agents",
            (H, ".codex/agents"),
            SubagentFormat::CodexToml,
        )),
    },
    Agent {
        id: "opencode",
        name: "OpenCode",
        detect: (C, "opencode"),
        project_skills: ".agents/skills",
        user_skills: (H, ".agents/skills"),
        subagents: Some((
            ".opencode/agents",
            (C, "opencode/agents"),
            SubagentFormat::OpencodeMd,
        )),
    },
    Agent {
        id: "github-copilot",
        name: "GitHub Copilot",
        detect: (H, ".copilot"),
        project_skills: ".agents/skills",
        user_skills: (H, ".agents/skills"),
        subagents: Some((
            ".github/agents",
            (H, ".copilot/agents"),
            SubagentFormat::CopilotMd,
        )),
    },
    shared("amp", "Amp", (C, "amp")),
    shared("cline", "Cline", (H, ".cline")),
    shared("crush", "Crush", (C, "crush")),
    shared("cursor", "Cursor", (H, ".cursor")),
    shared("droid", "Droid", (H, ".factory")),
    shared("gemini-cli", "Gemini CLI", (H, ".gemini")),
    shared("goose", "Goose", (C, "goose")),
    shared("junie", "Junie", (H, ".junie")),
    shared("kilo", "Kilo Code", (H, ".kilocode")),
    shared("kiro-cli", "Kiro CLI", (H, ".kiro")),
    shared("mistral-vibe", "Mistral Vibe", (H, ".vibe")),
    shared("openhands", "OpenHands", (H, ".openhands")),
    shared("qwen-code", "Qwen Code", (H, ".qwen")),
    shared("roo", "Roo Code", (H, ".roo")),
    shared("warp", "Warp", (H, ".warp")),
    shared("windsurf", "Windsurf", (H, ".codeium/windsurf")),
    shared("zed", "Zed", (C, "zed")),
    own("bob", "IBM Bob", ".bob/skills", ".bob"),
    own("codebuddy", "CodeBuddy", ".codebuddy/skills", ".codebuddy"),
    own("continue", "Continue", ".continue/skills", ".continue"),
    own("kode", "Kode", ".kode/skills", ".kode"),
    own("neovate", "Neovate", ".neovate/skills", ".neovate"),
    own("trae", "Trae", ".trae/skills", ".trae"),
];

fn root(r: Root) -> Result<PathBuf> {
    match r {
        Root::Home => paths::home(),
        Root::ConfigHome => paths::config_home(),
    }
}

pub fn at(r: (Root, &str)) -> Result<PathBuf> {
    Ok(root(r.0)?.join(r.1))
}

impl Agent {
    pub fn installed(&self) -> bool {
        at(self.detect).map(|p| p.exists()).unwrap_or(false)
    }

    /// Whether the tool reads the shared `.agents/skills` folder in a project.
    pub fn reads_shared(&self) -> bool {
        self.project_skills == ".agents/skills"
    }
}

/// The agents to act for: `auto` means every detected tool, else a comma list.
pub fn selected(setting: &str) -> Vec<&'static Agent> {
    if setting.trim() == "auto" || setting.trim().is_empty() {
        return AGENTS.iter().filter(|a| a.installed()).collect();
    }
    let ids: Vec<&str> = setting.split(',').map(str::trim).collect();
    AGENTS.iter().filter(|a| ids.contains(&a.id)).collect()
}

/// The agents that matter in a project: the ones selected on this machine, plus
/// any whose folder already exists in the project (a colleague uses it).
pub fn for_project(setting: &str, project: &Path) -> Vec<&'static Agent> {
    let mut out = selected(setting);
    for a in AGENTS {
        let marker = a.project_skills.split('/').next().unwrap_or("");
        let sub = a
            .subagents
            .map(|s| s.0.split('/').next().unwrap_or("").to_string());
        let present = (!a.reads_shared() && project.join(marker).exists())
            || sub.is_some_and(|m| project.join(m).exists());
        if present && !out.iter().any(|o| o.id == a.id) {
            out.push(a);
        }
    }
    out
}

pub fn by_id(id: &str) -> Option<&'static Agent> {
    AGENTS.iter().find(|a| a.id == id)
}
