//! Cross-harness `browser-close` example hook reminding the agent to close Playwright browsers left open at Stop.

use crate::examples::hook::Answer;
use hookloom_core::dispatch::payload::{Payload, event_name, string_field};
use hookloom_core::dispatch::transcript::tools_this_turn;
use hookloom_core::events::Harness;
use regex::Regex;
use serde_json::{Value, json};
use std::path::Path;
use std::sync::LazyLock;

/// Blocking Stop reason reminding the agent to close shared Playwright browser sessions.
pub const REASON: &str = "This turn used the Playwright browser and left it open. An open browser holds the shared browser profile and blocks other sessions' browsers. If you are done with it, close it with the browser_close tool and end the turn. If the next step of this task needs the same page, say so in one line and end the turn; this reminder is not repeated.";

static BROWSER_TOOL_RE: LazyLock<Option<Regex>> =
    LazyLock::new(|| Regex::new(r"^mcp__.*playwright.*__browser_").ok());

const CLOSE_SUFFIX: &str = "__browser_close";

/// Returns whether a Playwright MCP browser tool ran in `tools` after any `__browser_close` (or with none).
#[must_use]
pub fn left_open(tools: &[String]) -> bool {
    let Some(re) = BROWSER_TOOL_RE.as_ref() else {
        return false;
    };
    let Some(last_open_idx) = tools
        .iter()
        .rposition(|name| re.is_match(name) && !name.ends_with(CLOSE_SUFFIX))
    else {
        return false;
    };
    !tools[last_open_idx + 1..]
        .iter()
        .any(|name| re.is_match(name) && name.ends_with(CLOSE_SUFFIX))
}

/// Evaluates `browser-close` across any supported harness transcript (`claude`, `codex`, `antigravity`).
#[must_use]
pub fn run(harness: Harness, input: &Payload) -> Answer {
    if input.get("stop_hook_active").and_then(Value::as_bool) == Some(true) {
        return None;
    }
    if event_name(harness, input) != Some("Stop") {
        return None;
    }
    let transcript = string_field(input, "transcript_path")?;
    let path = Path::new(transcript);
    if !path.exists() {
        return None;
    }
    let tools = tools_this_turn(harness, path, Some(REASON), None);
    if left_open(&tools) {
        Some(json!({ "decision": "block", "reason": REASON }))
    } else {
        None
    }
}
