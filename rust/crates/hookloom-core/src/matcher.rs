//! Matcher evaluation preserving each harness's exact string vs regular-expression rules.

use crate::error::HookloomError;
use crate::events::Harness;
use regex::Regex;
use std::sync::LazyLock;

static CLAUDE_EXACT: LazyLock<Option<Regex>> =
    LazyLock::new(|| Regex::new(r"^[A-Za-z0-9_\- ,|]*$").ok());
static NARROW_EXACT: LazyLock<Option<Regex>> =
    LazyLock::new(|| Regex::new(r"^[A-Za-z0-9_|]*$").ok());

fn is_narrow_event(event: &str) -> bool {
    matches!(event, "FileChanged" | "StopFailure")
}

fn alternatives<'a>(harness: Harness, event: &str, matcher: &'a str) -> Option<Vec<&'a str>> {
    match harness {
        Harness::Codex | Harness::Antigravity => NARROW_EXACT
            .as_ref()
            .filter(|re| re.is_match(matcher))
            .map(|_| matcher.split('|').collect()),
        Harness::Claude if is_narrow_event(event) => NARROW_EXACT
            .as_ref()
            .filter(|re| re.is_match(matcher))
            .map(|_| matcher.split('|').collect()),
        Harness::Claude => CLAUDE_EXACT
            .as_ref()
            .filter(|re| re.is_match(matcher))
            .map(|_| matcher.split(['|', ',']).map(str::trim).collect()),
    }
}

/// Returns `true` when `matcher` matches every occurrence of an event (`""` or `"*"`).
#[must_use]
pub fn matches_everything(matcher: &str) -> bool {
    matcher.is_empty() || matcher == "*"
}

/// Evaluates whether `matcher` selects an occurrence whose candidate names are `values`.
pub fn matches_matcher(
    harness: Harness,
    event: &str,
    matcher: &str,
    values: &[&str],
) -> Result<bool, HookloomError> {
    if matches_everything(matcher) {
        return Ok(true);
    }
    if let Some(exact) = alternatives(harness, event, matcher) {
        return Ok(values.iter().any(|value| exact.contains(value)));
    }
    let pattern = Regex::new(matcher).map_err(|err| HookloomError::InvalidRegex {
        pattern: matcher.to_owned(),
        message: err.to_string(),
    })?;
    Ok(values.iter().any(|value| pattern.is_match(value)))
}
