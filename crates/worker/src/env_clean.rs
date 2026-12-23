//! Centralized environment scrubbing for every child process spawned by the worker.

/// Environment variables stripped from every child process (agents, git, setup hooks,
/// CLI detection) so neither worker nor single-box server secrets leak into child env.
pub const STRIPPED_CHILD_ENV_VARS: &[&str] = &[
    "CLAUDECODE",
    "CLAUDE_CODE_ENTRYPOINT",
    "OPENROUTER_MANAGEMENT_KEY",
    "OPENROUTER_PROVISIONING_KEY",
    "SIDEFLEET_TOKEN",
    "SIDEFLEET_WALLET_KEY",
    "SIDEFLEET_DEV_KEY",
    "SIDEFLEET_WORKER_TOKENS",
    "DATABASE_URL",
    "SIDEFLEET_VAPID_PRIVATE_KEY",
];

/// Ambient LLM provider / opencode config variables stripped specifically on budgeted
/// opencode runs before injecting the scoped OpenRouter key and fail-closed config.
pub const BUDGET_AMBIENT_PROVIDER_ENV_VARS: &[&str] = &[
    "ANTHROPIC_API_KEY",
    "OPENAI_API_KEY",
    "GEMINI_API_KEY",
    "GOOGLE_API_KEY",
    "OPENROUTER_API_KEY",
    "OPENCODE_CONFIG",
    "OPENCODE_CONFIG_DIR",
    "OPENCODE_CONFIG_CONTENT",
];

/// Strip worker and server secrets from a `tokio::process::Command`.
pub fn clean_child_env(cmd: &mut tokio::process::Command) -> &mut tokio::process::Command {
    for var in STRIPPED_CHILD_ENV_VARS {
        cmd.env_remove(var);
    }
    cmd
}

/// Strip worker and server secrets from a `std::process::Command`.
pub fn clean_std_child_env(cmd: &mut std::process::Command) -> &mut std::process::Command {
    for var in STRIPPED_CHILD_ENV_VARS {
        cmd.env_remove(var);
    }
    cmd
}

/// Strip ambient provider keys and opencode config paths before injecting a scoped budget key.
pub fn strip_budget_provider_env(cmd: &mut tokio::process::Command) -> &mut tokio::process::Command {
    for var in BUDGET_AMBIENT_PROVIDER_ENV_VARS {
        cmd.env_remove(var);
    }
    cmd
}
