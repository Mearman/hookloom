//! Built-in `blocked-fetch` example hook suggesting browser tools when HTTP fetches hit walls.

use crate::examples::hook::{Answer, context, shell_command, tool_name, tool_output};
use hookloom_core::dispatch::payload::Payload;
use regex::Regex;
use std::sync::LazyLock;

/// Advisory guidance emitted when a page fetch hits an anti-bot or auth wall.
pub const ADVICE: &str = "A page fetch was refused or blocked. Try an available browser tool before reporting the page unreadable. If the browser also meets a login, paywall or bot wall, name the block and ask the user for a way in. Never put a credential in a URL or in code passed to the browser.";

static STRONG_RE: LazyLock<Option<Regex>> = LazyLock::new(|| {
    Regex::new(r"(?is)Unable to verify if domain .{0,200}? is safe to fetch|is not safe to fetch|Just a moment\.\.\.|Attention Required! \| Cloudflare|Enable JavaScript and cookies to continue|Checking your browser before accessing|cf-chl-bypass").ok()
});

static WEAK_RE: LazyLock<Option<Regex>> = LazyLock::new(|| {
    Regex::new(r"(?i)HTTP/[\d.]+ (?:401|403|429)\b|\bstatus(?: code)?[: ]+(?:401|403|429)\b|Request failed with status code (?:401|403|429)|\b(?:403|401|429)\b[ :]+(?:Forbidden|Unauthori[sz]ed|Too Many Requests)|Access Denied|Request blocked|captcha|robot or human").ok()
});

static FETCHING_CMD_RE: LazyLock<Option<Regex>> =
    LazyLock::new(|| Regex::new(r"(?:^|[\s;&|(])(?:curl|wget|http|https)\s").ok());

static BROWSER_TOOL_RE: LazyLock<Option<Regex>> =
    LazyLock::new(|| Regex::new(r"(?i)playwright|browser|chrome").ok());

/// Evaluates whether a tool execution hit a fetch block without already using a browser tool.
#[must_use]
pub fn blocked(tool: &str, command: Option<&str>, output: &str) -> bool {
    if BROWSER_TOOL_RE.as_ref().is_some_and(|re| re.is_match(tool)) {
        return false;
    }
    if STRONG_RE.as_ref().is_some_and(|re| re.is_match(output)) {
        return true;
    }
    if tool == "WebFetch" {
        return WEAK_RE.as_ref().is_some_and(|re| re.is_match(output));
    }
    tool == "Bash"
        && command.is_some_and(|c| FETCHING_CMD_RE.as_ref().is_some_and(|re| re.is_match(c)))
        && WEAK_RE.as_ref().is_some_and(|re| re.is_match(output))
}

/// Evaluates `blocked-fetch` against `input`.
#[must_use]
pub fn run(input: &Payload) -> Answer {
    let tool = tool_name(input)?;
    if blocked(tool, shell_command(input), &tool_output(input)) {
        context("PostToolUse", ADVICE)
    } else {
        None
    }
}
