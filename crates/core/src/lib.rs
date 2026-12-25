//! Shared types for Sidefleet: run/worker models, the wire types exchanged
//! between the control plane (`sidefleet serve`) and the worker (`sidefleet run`),
//! the coding agents a task can run with and the mapping of each agent's output
//! to run events, and redaction of anything that looks like a secret.

pub mod agent;
pub mod models;
pub mod page;
pub mod policy;
pub mod redact;
pub mod secret;
pub mod stream;
pub mod stream_antigravity;
pub mod stream_codex;
pub mod stream_opencode;
pub mod usage;

pub use agent::{auth_failure, result_usage_limit, Agent, AgentStream, AGENTS, CLAUDE_EFFORTS, CLAUDE_MODELS, CODEX_EFFORTS};
pub use models::*;
pub use page::{SHOW_HTML_TOOL, MAX_PAGE_BYTES};
pub use secret::SecretString;
pub use redact::{find_credential, redact, redact_tool_input, summarize_tool_input};
pub use stream::{map_stream_line, usage_limit_in, ClaudeStream, MappedLine, LIVE_TEXT, LIVE_TEXT_MAX_BYTES, TOOL_RESULT_MAX_BYTES};
pub use usage::{extract_run_usage, ModelUsageEntry};

/// "1 machine", "3 machines", "0 machines": a count with its noun, for messages people read.
pub fn plural(n: impl Into<u64>, one: &str) -> String {
    let n = n.into();
    format!("{n} {one}{}", if n == 1 { "" } else { "s" })
}

#[cfg(test)]
mod plural_tests {
    #[test]
    fn counts_read_in_singular_and_plural() {
        assert_eq!(super::plural(1u32, "machine"), "1 machine");
        assert_eq!(super::plural(0u32, "model"), "0 models");
        assert_eq!(super::plural(3u32, "run"), "3 runs");
    }
}
