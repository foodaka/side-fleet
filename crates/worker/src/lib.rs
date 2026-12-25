//! Sidefleet worker: detects the coding agents installed on this machine,
//! registers with the control plane, claims runs for repos it has checked out,
//! and executes them with the local Claude Code CLI, streaming narration back.

pub mod agent;
pub mod approval;
pub mod budget;
pub mod checkpoint;
pub mod cleanup;
pub mod client;
pub mod commands;
pub mod detect;
pub mod diff;
pub mod env_clean;
pub mod handoff;
pub mod integrate;
pub mod new_repo;
pub mod openrouter;
pub mod page;
pub mod pr;
pub mod pr_text;
pub mod topic;
pub mod setup;
pub mod signin;
pub mod snapshot;
pub mod updater;
pub mod worker;
