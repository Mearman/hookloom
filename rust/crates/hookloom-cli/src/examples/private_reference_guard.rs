//! Refuses introducing private GitHub repository names into public repository files, commits, or issues.

use crate::examples::hook::{Answer, deny, shell_command};
use crate::examples::private_references::{
    ESCAPE, Lookups, added_private_references, existing_directory, origin_repository,
    repository_writes, visibility_cache_path,
};
use hookloom_core::dispatch::payload::{Payload, string_field, tool_input};
use hookloom_core::paths::EnvMap;
use serde_json::{Map, Value};
use std::fs;
use std::path::{Path, PathBuf};

struct RepoChange {
    target: String,
    added: String,
    previous: String,
}

fn previous_content(path: &Path) -> String {
    fs::read_to_string(path).unwrap_or_default()
}

fn file_change(tool: &str, input: &Map<String, Value>) -> Option<(String, String, String)> {
    let path = input
        .get("file_path")
        .or_else(|| input.get("notebook_path"))
        .and_then(Value::as_str)?;
    let field_str = |name: &str| {
        input
            .get(name)
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned()
    };
    match tool {
        "Write" => Some((
            path.to_owned(),
            previous_content(Path::new(path)),
            field_str("content"),
        )),
        "Edit" => Some((
            path.to_owned(),
            field_str("old_string"),
            field_str("new_string"),
        )),
        "NotebookEdit" => Some((path.to_owned(), String::new(), field_str("new_source"))),
        _ => None,
    }
}

fn collect_changes(input: &Payload) -> Vec<RepoChange> {
    let cwd = string_field(input, "cwd")
        .map(PathBuf::from)
        .unwrap_or_else(|| std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")));
    let tool = string_field(input, "tool_name").unwrap_or("");
    if tool == "Bash"
        && let Some(command) = shell_command(input)
    {
        return repository_writes(command, &cwd)
            .into_iter()
            .map(|w| RepoChange {
                target: w.target,
                added: format!("{}\n{command}", w.files),
                previous: String::new(),
            })
            .collect();
    }
    let Some((path, previous, added)) = file_change(tool, tool_input(input)) else {
        return Vec::new();
    };
    let dir = existing_directory(Path::new(&path), &|d| d.is_dir());
    let Some(target) = origin_repository(&dir) else {
        return Vec::new();
    };
    vec![RepoChange {
        target,
        added,
        previous,
    }]
}

/// Formats actionable denial explanation when `repositories` would be leaked into public `target`.
#[must_use]
pub fn explanation(repositories: &[String], target: &str) -> String {
    let plural = if repositories.len() == 1 {
        "is a private repository"
    } else {
        "are private repositories"
    };
    format!(
        "It adds a reference to {}, which {plural}, to {target}, which is public. A public repository, issue, pull request or commit must not name a private one: the name alone tells a reader the project exists. Describe the work without the repository's name or link, or put the text where it belongs in the private repository. If naming it is deliberate, run the command again with `{ESCAPE}=1` in front.",
        repositories.join(", ")
    )
}

/// Evaluates `private-reference-guard` against injected `lookups`.
#[must_use]
pub fn guard(input: &Payload, lookups: &Lookups<'_>) -> Answer {
    for change in collect_changes(input) {
        let added =
            added_private_references(&change.added, &change.previous, &change.target, lookups);
        if !added.is_empty() {
            return deny(&explanation(&added, &change.target));
        }
    }
    None
}

/// Evaluates `private-reference-guard` using live `gh` queries cached under `env`.
#[must_use]
pub fn run(input: &Payload, env: &EnvMap) -> Answer {
    let lookups = Lookups::with_gh(visibility_cache_path(env));
    guard(input, &lookups)
}
