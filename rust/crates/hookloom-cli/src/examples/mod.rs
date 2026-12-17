//! Built-in example hooks catalogue, registry installation helpers, and hook evaluators.

pub mod agent_session_sync;
pub mod blocked_fetch;
pub mod browser_close;
pub mod catalogue;
pub mod codex_patch;
pub mod dash;
pub mod dash_guard;
pub mod default_branch_health;
pub mod dewrap;
pub mod github_rate_limit;
pub mod hook;
pub mod install;
pub mod issue_comment_guard;
pub mod pressure;
pub mod private_reference_guard;
pub mod private_references;
pub mod repository_metadata;

use hookloom_core::dispatch::payload::Payload;
use hookloom_core::error::HookloomError;
use hookloom_core::events::Harness;
use hookloom_core::paths::EnvMap;

/// Dispatches built-in example hook `name` against parsed hook payload `input`.
pub fn dispatch_example(
    name: &str,
    harness: Harness,
    input: &Payload,
    env: &EnvMap,
) -> Result<hook::Answer, HookloomError> {
    match name {
        "agent-session-sync" => agent_session_sync::run(harness, input, env),
        "blocked-fetch" => Ok(blocked_fetch::run(input)),
        "github-rate-limit" => Ok(github_rate_limit::run(input)),
        "repository-metadata" => Ok(repository_metadata::run(input)),
        "browser-close" => Ok(browser_close::run(harness, input)),
        "dash-guard" => Ok(dash_guard::run(input)),
        "dewrap" => Ok(dewrap::run(input)),
        "private-reference-guard" => Ok(private_reference_guard::run(input, env)),
        "issue-comment-guard" => Ok(issue_comment_guard::run(input)),
        "default-branch-health" => default_branch_health::run(input, env),
        _ => Err(HookloomError::Registry(format!(
            "there is no example called {name}; hookloom examples lists them"
        ))),
    }
}
