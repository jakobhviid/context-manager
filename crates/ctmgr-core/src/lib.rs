//! The library behind `ctmgr`. The CLI resolves arguments, calls one function
//! here, and renders the typed result as text or `--json`.

pub mod agents;
pub mod agentsmd;
pub mod check;
pub mod config;
pub mod deps;
pub mod edits;
pub mod fsx;
pub mod git;
pub mod hash;
pub mod init;
pub mod install;
pub mod item;
pub mod names;
pub mod paths;
pub mod registry;
pub mod render;
pub mod search;
pub mod setup;
pub mod space;
pub mod state;
pub mod status;
pub mod ui;
pub mod upload;
