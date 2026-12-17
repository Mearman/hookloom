//! Built-in `repository-metadata` example hook prompting to set GitHub description and topics after repo creation/fork/rename/transfer.

use crate::examples::hook::{Answer, command_words, context, shell_command, tool_output};
use hookloom_core::dispatch::payload::Payload;
use regex::Regex;
use std::sync::LazyLock;

static TRANSFER_ROUTE_RE: LazyLock<Option<Regex>> =
    LazyLock::new(|| Regex::new(r"^/?repos/([\w.-]+/[\w.-]+)/transfer$").ok());

static REPOSITORY_URL_RE: LazyLock<Option<Regex>> =
    LazyLock::new(|| Regex::new(r"https://github\.com/([\w.-]+/[\w.-]+)").ok());

static FAILURE_RE: LazyLock<Option<Regex>> = LazyLock::new(|| {
    Regex::new(r"(?i)\b(?:HTTP [45]\d\d|GraphQL: [^\n]*?(?:Could not|Name already exists)|failed to |error:)").ok()
});

/// Detected repository lifecycle action (`created`, `forked`, `renamed`, or `transferred`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Change {
    /// Action verb (`"created"`, `"forked"`, `"renamed"`, `"transferred"`).
    pub what: &'static str,
    /// `owner/repo` slug or `"OWNER/REPO"` when output did not carry the URL.
    pub repository: String,
}

fn action_verb(action: &str) -> Option<&'static str> {
    match action {
        "create" => Some("created"),
        "fork" => Some("forked"),
        "rename" => Some("renamed"),
        _ => None,
    }
}

fn is_gh_program(word: &str) -> bool {
    word.split('/').next_back() == Some("gh")
}

fn change_of(words: &[String], output: &str) -> Option<Change> {
    let prog = words.first()?;
    if !is_gh_program(prog) {
        return None;
    }
    let positional: Vec<&str> = words[1..]
        .iter()
        .map(String::as_str)
        .filter(|w| !w.starts_with('-'))
        .collect();
    let group = *positional.first()?;
    let action = positional.get(1).copied().unwrap_or("");
    if group == "repo"
        && let Some(what) = action_verb(action)
    {
        let repository = REPOSITORY_URL_RE
            .as_ref()
            .and_then(|re| re.captures(output))
            .and_then(|caps| caps.get(1))
            .map_or_else(|| "OWNER/REPO".to_owned(), |m| m.as_str().to_owned());
        return Some(Change { what, repository });
    }
    if group != "api" {
        return None;
    }
    for word in positional.iter().skip(1) {
        if let Some(caps) = TRANSFER_ROUTE_RE.as_ref().and_then(|re| re.captures(word))
            && let Some(slug) = caps.get(1)
        {
            return Some(Change {
                what: "transferred",
                repository: slug.as_str().to_owned(),
            });
        }
    }
    None
}

/// Evaluates whether a shell command created, forked, renamed, or transferred a GitHub repository.
#[must_use]
pub fn repository_change(command: &str, output: &str) -> Option<Change> {
    if FAILURE_RE.as_ref().is_some_and(|re| re.is_match(output)) {
        return None;
    }
    command_words(command)
        .into_iter()
        .find_map(|words| change_of(&words, output))
}

/// Advisory instruction prompting `gh repo edit` for description and topics.
#[must_use]
pub fn advice(change: &Change) -> String {
    let repo = &change.repository;
    format!(
        "The repository {repo} was {}. Set its description and topics now, and again whenever its purpose or name changes: `gh repo edit {repo} --description '<what it is and who it is for, in one sentence>' --add-topic <topic> --add-topic <topic>`, then read them back with `gh repo view {repo} --json description,repositoryTopics`. A repository without both is unfinished.",
        change.what
    )
}

/// Evaluates `repository-metadata` against `input`.
#[must_use]
pub fn run(input: &Payload) -> Answer {
    let command = shell_command(input)?;
    let change = repository_change(command, &tool_output(input))?;
    context("PostToolUse", &advice(&change))
}
